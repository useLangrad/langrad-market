// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {BadToken, BadTokenTest, Test} from "./Test.sol";
import {Controlled, Guard, IERC20, Moves} from "../src/Base.sol";
import {Token} from "../src/Token.sol";
import {Orders} from "../src/Orders.sol";

/// Takes ETH or refuses it, and can try to get into the contract again while it is paid.
contract Wallet {
    bool public refuses;
    address public target;
    bytes public data;
    bool public tried;
    bool public gotIn;
    bytes4 public reentryError;

    function refuse(bool yes_) external {
        refuses = yes_;
    }

    function reenter(address target_, bytes calldata data_) external {
        target = target_;
        data = data_;
    }

    function pay(Orders o, bytes32 order, uint256 expiry) external payable {
        o.pay{value: msg.value}(order, expiry);
    }

    receive() external payable {
        require(!refuses, "no");
        if (target == address(0) || tried) return;
        tried = true;
        bytes memory ret;
        (gotIn, ret) = target.call(data);
        if (!gotIn && ret.length >= 4) reentryError = bytes4(ret);
    }
}

contract OrdersTest is Test {
    Token t;
    Orders o;
    address constant BUILDER = address(0xA009);
    bytes32 constant ORDER = "order";
    bytes32 constant RESULT = "result";
    uint256 constant WAIT = 7 days;

    function setUp() public {
        vm.warp(START);
        t = newToken();
        o = new Orders(t, TREASURY, OWNER, GUARDIAN, BUILDER, WAIT);
        give(t, BUYER, 1000);
        vm.prank(BUYER);
        t.approve(address(o), type(uint256).max);
        vm.deal(BUYER, 10 ether);
        vm.deal(STRANGER, 10 ether);
    }

    function state(address payer, bytes32 order) internal view returns (Orders.State s) {
        (,,, s) = o.orders(payer, order);
    }

    function payEth(address who, bytes32 order, uint256 amount) internal {
        vm.prank(who);
        o.pay{value: amount}(order, START + 1 hours);
    }

    /// External on purpose: a refused `new` placed directly in a test ends that test early.
    function make(IERC20 token, address treasury, address owner, address builder, uint256 wait) external {
        new Orders(token, treasury, owner, GUARDIAN, builder, wait);
    }

    function test_constructor() public {
        eq(address(o.token()), address(t), "token");
        eq(o.treasury(), TREASURY, "treasury");
        eq(o.owner(), OWNER, "owner");
        eq(o.guardian(), GUARDIAN, "guardian");
        eq(o.builder(), BUILDER, "builder");
        eq(o.wait(), WAIT, "wait");

        vm.expectRevert(Moves.NotAToken.selector);
        this.make(IERC20(STRANGER), TREASURY, OWNER, BUILDER, WAIT);
        vm.expectRevert(Orders.BadTreasury.selector);
        this.make(t, address(0), OWNER, BUILDER, WAIT);
        vm.expectRevert(Orders.BadTreasury.selector);
        this.make(t, address(t), OWNER, BUILDER, WAIT);
        vm.expectRevert(Controlled.ZeroAddress.selector);
        this.make(t, TREASURY, address(0), BUILDER, WAIT);
        vm.expectRevert(Controlled.ZeroAddress.selector);
        this.make(t, TREASURY, OWNER, address(0), WAIT);
        vm.expectRevert(Orders.BadWait.selector);
        this.make(t, TREASURY, OWNER, BUILDER, 1 hours - 1);
        vm.expectRevert(Orders.BadWait.selector);
        this.make(t, TREASURY, OWNER, BUILDER, 30 days + 1);
        this.make(t, TREASURY, OWNER, BUILDER, 1 hours);
        this.make(t, TREASURY, OWNER, BUILDER, 30 days);
    }

    function test_payWithEth() public {
        vm.expectEmit(address(o));
        emit Orders.Paid(ORDER, BUYER, false, 1 ether, START);
        vm.prank(BUYER);
        o.pay{value: 1 ether}(ORDER, START);
        (uint256 amount, uint64 paidAt, bool inToken, Orders.State s) = o.orders(BUYER, ORDER);
        eq(amount, 1 ether, "amount");
        eq(paidAt, START, "time");
        yes(!inToken, "in ETH");
        yes(s == Orders.State.Paid, "paid");
        eq(address(o).balance, 1 ether, "held");
        eq(BUYER.balance, 9 ether, "payer");
        eq(o.owedEth(TREASURY), 0, "nothing is the treasury's yet");
    }

    function test_payWithTokens() public {
        vm.expectEmit(address(o));
        emit Orders.Paid(ORDER, BUYER, true, 100, START);
        vm.prank(BUYER);
        o.payToken(ORDER, 100, START);
        (uint256 amount,, bool inToken, Orders.State s) = o.orders(BUYER, ORDER);
        eq(amount, 100, "amount");
        yes(inToken, "in tokens");
        yes(s == Orders.State.Paid, "paid");
        eq(t.balanceOf(address(o)), 100, "held");
        eq(t.balanceOf(BUYER), 900, "payer");
    }

    function test_payRefusals() public {
        refuse(BUYER, Orders.ZeroAmount.selector);
        o.pay(ORDER, START);
        refuse(BUYER, Orders.ZeroAmount.selector);
        o.payToken(ORDER, 0, START);
        vm.expectRevert(Orders.Expired.selector);
        vm.prank(BUYER);
        o.pay{value: 1}(ORDER, START - 1);
        refuse(BUYER, Orders.Expired.selector);
        o.payToken(ORDER, 1, START - 1);
        refuse(BUYER, Token.BalanceTooLow.selector);
        o.payToken(ORDER, 1001, START);
        yes(state(BUYER, ORDER) == Orders.State.None, "a failed payment leaves no record");

        payEth(BUYER, ORDER, 1);
        vm.expectRevert(Orders.AlreadyPaid.selector);
        vm.prank(BUYER);
        o.pay{value: 1}(ORDER, START);
        refuse(BUYER, Orders.AlreadyPaid.selector);
        o.payToken(ORDER, 1, START);

        // Another person can pay an order of the same name; it is their own.
        payEth(STRANGER, ORDER, 2);
        (uint256 amount,,,) = o.orders(STRANGER, ORDER);
        eq(amount, 2, "the stranger's own order");
        (amount,,,) = o.orders(BUYER, ORDER);
        eq(amount, 1, "the buyer's order is as it was");
    }

    function test_plainEthIsRefused() public {
        vm.prank(BUYER);
        (bool ok,) = address(o).call{value: 1}("");
        yes(!ok, "ETH without an order is not taken");
    }

    function test_withoutToken() public {
        Orders plain = new Orders(IERC20(address(0)), TREASURY, OWNER, GUARDIAN, BUILDER, WAIT);
        refuse(BUYER, Orders.NoToken.selector);
        plain.payToken(ORDER, 1, START);
        vm.prank(BUYER);
        plain.pay{value: 1}(ORDER, START);
        eq(address(plain).balance, 1, "ETH is taken");
    }

    function test_deliver() public {
        payEth(BUYER, ORDER, 1 ether);
        refuse(STRANGER, Controlled.NotAllowed.selector);
        o.deliver(BUYER, ORDER, RESULT);
        refuse(OWNER, Controlled.NotAllowed.selector);
        o.deliver(BUYER, ORDER, RESULT);
        refuse(BUILDER, Orders.NotOpen.selector);
        o.deliver(STRANGER, ORDER, RESULT);

        vm.expectEmit(address(o));
        emit Orders.Delivered(ORDER, BUYER, RESULT);
        vm.prank(BUILDER);
        o.deliver(BUYER, ORDER, RESULT);
        yes(state(BUYER, ORDER) == Orders.State.Delivered, "delivered");
        eq(o.owedEth(TREASURY), 1 ether, "the treasury's");
        eq(o.owedEth(BUYER), 0, "not the payer's");

        refuse(BUILDER, Orders.NotOpen.selector);
        o.deliver(BUYER, ORDER, RESULT);
        refuse(BUILDER, Orders.NotOpen.selector);
        o.refund(BUYER, ORDER);
        vm.warp(START + WAIT + 1);
        refuse(BUYER, Orders.NotOpen.selector);
        o.refund(BUYER, ORDER);

        vm.expectEmit(address(o));
        emit Orders.Withdrawn(TREASURY, false, 1 ether);
        vm.prank(STRANGER);
        o.withdraw(TREASURY);
        eq(TREASURY.balance, 1 ether, "paid out to the treasury, whoever asks");
        eq(address(o).balance, 0, "nothing left");
        refuse(STRANGER, Orders.NothingOwed.selector);
        o.withdraw(TREASURY);
    }

    function test_deliverTokens() public {
        vm.prank(BUYER);
        o.payToken(ORDER, 100, START);
        vm.prank(BUILDER);
        o.deliver(BUYER, ORDER, RESULT);
        eq(o.owedTokens(TREASURY), 100, "the treasury's");
        eq(o.owedEth(TREASURY), 0, "no ETH");
        refuse(STRANGER, Orders.NothingOwed.selector);
        o.withdraw(TREASURY);
        vm.expectEmit(address(o));
        emit Orders.Withdrawn(TREASURY, true, 100);
        vm.prank(STRANGER);
        o.withdrawTokens(TREASURY);
        eq(t.balanceOf(TREASURY), 100, "paid out");
        refuse(STRANGER, Orders.NothingOwed.selector);
        o.withdrawTokens(TREASURY);
    }

    function test_builderRefundsAtAnyTime() public {
        payEth(BUYER, ORDER, 1 ether);
        vm.expectEmit(address(o));
        emit Orders.Refunded(ORDER, BUYER, 1 ether);
        vm.prank(BUILDER);
        o.refund(BUYER, ORDER);
        yes(state(BUYER, ORDER) == Orders.State.Refunded, "refunded");
        eq(o.owedEth(BUYER), 1 ether, "the payer's again");
        vm.prank(BUYER);
        o.withdraw(BUYER);
        eq(BUYER.balance, 10 ether, "back in full");
        refuse(BUILDER, Orders.NotOpen.selector);
        o.deliver(BUYER, ORDER, RESULT);
        // The name is used up for this payer.
        vm.expectRevert(Orders.AlreadyPaid.selector);
        vm.prank(BUYER);
        o.pay{value: 1}(ORDER, START);
    }

    function test_anyoneRefundsAfterTheWait() public {
        vm.prank(BUYER);
        o.payToken(ORDER, 100, START);
        refuse(BUYER, Orders.TooEarly.selector);
        o.refund(BUYER, ORDER);
        vm.warp(START + WAIT);
        refuse(STRANGER, Orders.TooEarly.selector);
        o.refund(BUYER, ORDER);
        vm.warp(START + WAIT + 1);
        vm.prank(STRANGER);
        o.refund(BUYER, ORDER);
        eq(o.owedTokens(BUYER), 100, "the payer's, not the caller's");
        eq(o.owedTokens(STRANGER), 0, "nothing for the caller");
        vm.prank(STRANGER);
        o.withdrawTokens(BUYER);
        eq(t.balanceOf(BUYER), 1000, "back in full");
    }

    function test_refundOfNothing() public {
        vm.warp(START + WAIT + 1);
        refuse(BUILDER, Orders.NotOpen.selector);
        o.refund(BUYER, ORDER);
        refuse(STRANGER, Orders.NotOpen.selector);
        o.refund(BUYER, ORDER);
    }

    function test_lateDeliveryStillCountsUntilSomebodyRefunds() public {
        payEth(BUYER, ORDER, 1 ether);
        vm.warp(START + WAIT + 1);
        vm.prank(BUILDER);
        o.deliver(BUYER, ORDER, RESULT);
        eq(o.owedEth(TREASURY), 1 ether, "delivered late");
    }

    function test_pauseStopsOnlyNewPayments() public {
        payEth(BUYER, ORDER, 1 ether);
        payEth(BUYER, "second", 1 ether);
        refuse(STRANGER, Controlled.NotAllowed.selector);
        o.pause();
        vm.prank(GUARDIAN);
        o.pause();
        vm.expectRevert(Controlled.IsPaused.selector);
        vm.prank(BUYER);
        o.pay{value: 1}("third", START);
        refuse(BUYER, Controlled.IsPaused.selector);
        o.payToken("third", 1, START);

        vm.prank(BUILDER);
        o.deliver(BUYER, ORDER, RESULT);
        vm.prank(BUILDER);
        o.refund(BUYER, "second");
        o.withdraw(TREASURY);
        o.withdraw(BUYER);
        eq(TREASURY.balance, 1 ether, "delivered while paused");
        eq(BUYER.balance, 9 ether, "refunded while paused");

        vm.prank(OWNER);
        o.unpause();
        payEth(BUYER, "third", 1);
    }

    function test_setBuilder() public {
        refuse(BUILDER, Controlled.NotAllowed.selector);
        o.setBuilder(STRANGER);
        refuse(OWNER, Controlled.ZeroAddress.selector);
        o.setBuilder(address(0));
        vm.expectEmit(address(o));
        emit Orders.BuilderChanged(BUILDER, STRANGER);
        vm.prank(OWNER);
        o.setBuilder(STRANGER);

        payEth(BUYER, ORDER, 1);
        refuse(BUILDER, Controlled.NotAllowed.selector);
        o.deliver(BUYER, ORDER, RESULT);
        refuse(BUILDER, Orders.TooEarly.selector);
        o.refund(BUYER, ORDER);
        vm.prank(STRANGER);
        o.deliver(BUYER, ORDER, RESULT);
    }

    function test_aWalletThatRefusesEthKeepsItsClaim() public {
        Wallet w = new Wallet();
        w.pay{value: 1 ether}(o, ORDER, START);
        vm.prank(BUILDER);
        o.refund(address(w), ORDER);
        w.refuse(true);
        vm.expectRevert(Orders.SendFailed.selector);
        o.withdraw(address(w));
        eq(o.owedEth(address(w)), 1 ether, "still owed");
        w.refuse(false);
        o.withdraw(address(w));
        eq(address(w).balance, 1 ether, "paid once it takes ETH");
    }

    function test_noSecondWithdrawalFromInside() public {
        Wallet w = new Wallet();
        w.pay{value: 1 ether}(o, ORDER, START);
        payEth(BUYER, ORDER, 1 ether);
        vm.prank(BUILDER);
        o.refund(address(w), ORDER);
        w.reenter(address(o), abi.encodeCall(Orders.withdraw, (address(w))));
        o.withdraw(address(w));
        yes(w.tried(), "tried to reenter");
        yes(!w.gotIn(), "reentry stopped");
        yes(w.reentryError() == Guard.Reentered.selector, "stopped by the guard");
        eq(address(w).balance, 1 ether, "paid once");
        eq(address(o).balance, 1 ether, "the other order is untouched");
    }

    function testFuzz_ethGoesToExactlyOneSide(uint256 amount, bool delivered, uint256 late) public {
        amount = bound(amount, 1, 10 ether);
        late = bound(late, 0, 60 days);
        payEth(BUYER, ORDER, amount);
        vm.warp(START + late);
        if (delivered) {
            vm.prank(BUILDER);
            o.deliver(BUYER, ORDER, RESULT);
        } else {
            vm.prank(BUILDER);
            o.refund(BUYER, ORDER);
        }
        eq(o.owedEth(TREASURY) + o.owedEth(BUYER), amount, "owed once");
        eq(o.owedEth(delivered ? TREASURY : BUYER), amount, "to the right side");
        o.withdraw(delivered ? TREASURY : BUYER);
        eq(address(o).balance, 0, "nothing left");
    }

    function testFuzz_strangersCannotRefundEarly(uint256 after_) public {
        after_ = bound(after_, 0, WAIT);
        payEth(BUYER, ORDER, 1 ether);
        vm.warp(START + after_);
        refuse(STRANGER, Orders.TooEarly.selector);
        o.refund(BUYER, ORDER);
    }
}

contract OrdersBadTokenTest is BadTokenTest {
    Orders o;
    address constant BUILDER = address(0xA009);
    bytes32 constant ORDER = "order";

    function setUp() public {
        vm.warp(START);
        bad = new BadToken(BUYER, 1000);
        o = new Orders(IERC20(address(bad)), TREASURY, OWNER, GUARDIAN, BUILDER, 7 days);
        vm.prank(BUYER);
        bad.approve(address(o), type(uint256).max);
    }

    function test_tokensThatDoNotMoveExactlyAreRefused() public {
        bad.set(BadToken.Mode.ReturnsFalse);
        refuse(BUYER, Moves.TransferFailed.selector);
        o.payToken(ORDER, 100, START);
        bad.set(BadToken.Mode.MovesNothing);
        refuseAmount(BUYER, 100, 0);
        o.payToken(ORDER, 100, START);
        bad.set(BadToken.Mode.TakesFee);
        refuseAmount(BUYER, 100, 99);
        o.payToken(ORDER, 100, START);
        (,,, Orders.State s) = o.orders(BUYER, ORDER);
        yes(s == Orders.State.None, "no record of a refused payment");

        bad.set(BadToken.Mode.ReturnsNothing);
        vm.prank(BUYER);
        o.payToken(ORDER, 100, START);
        eq(bad.balanceOf(address(o)), 100, "a token that returns nothing is fine");
    }

    function test_noSecondPaymentFromInside() public {
        bad.reenter(address(o), abi.encodeCall(Orders.payToken, ("other", 1, START)));
        vm.prank(BUYER);
        o.payToken(ORDER, 100, START);
        stoppedReentry();
    }

    function test_noSecondWithdrawalFromInside() public {
        vm.prank(BUYER);
        o.payToken(ORDER, 100, START);
        vm.prank(BUILDER);
        o.refund(BUYER, ORDER);
        bad.reenter(address(o), abi.encodeCall(Orders.withdrawTokens, (BUYER)));
        o.withdrawTokens(BUYER);
        stoppedReentry();
        eq(bad.balanceOf(BUYER), 1000, "paid once");
    }
}

/// Random payments, deliveries, refunds and withdrawals by four people.
contract OrdersHandler is Test {
    Token public t;
    Orders public o;
    address public constant BUILDER = address(0xA009);
    uint256 public constant WAIT = 3 days;
    address[4] public people = [address(0xE1), address(0xE2), address(0xE3), address(0xE4)];
    address[] public payers;
    bytes32[] public names;
    uint256[6] public hits;
    uint256 public paidOutEth;
    uint256 public paidOutTokens;
    uint256 now_ = START;

    constructor() {
        vm.warp(START);
        t = newToken();
        o = new Orders(t, TREASURY, OWNER, GUARDIAN, BUILDER, WAIT);
        for (uint256 i; i < 4; ++i) {
            give(t, people[i], 1000 ether);
            vm.deal(people[i], 1000 ether);
            vm.prank(people[i]);
            t.approve(address(o), type(uint256).max);
        }
    }

    function count() external view returns (uint256) {
        return names.length;
    }

    /// Mostly the right caller, sometimes a wrong one. Refused calls are fine.
    function step(uint256 a, uint256 b, uint256 c, uint256 d) external {
        now_ += bound(d, 0, 2 days);
        vm.warp(now_);
        uint256 op = a % 6;
        address who = people[b % 4];
        if (op < 2) {
            bytes32 name = bytes32(names.length + 1);
            uint256 amount = bound(c, 1, 5 ether);
            vm.prank(who);
            if (op == 0) o.pay{value: amount}(name, now_);
            else o.payToken(name, amount, now_);
            payers.push(who);
            names.push(name);
            hits[op]++;
            return;
        }
        if (op < 4) {
            if (names.length == 0) return;
            uint256 i = c % names.length;
            vm.prank(b % 5 == 0 ? who : BUILDER);
            if (op == 2) {
                try o.deliver(payers[i], names[i], "r") {
                    hits[op]++;
                } catch {}
            } else {
                try o.refund(payers[i], names[i]) {
                    hits[op]++;
                } catch {}
            }
            return;
        }
        address account = c % 5 == 0 ? TREASURY : who;
        if (op == 4) {
            uint256 owed = o.owedEth(account);
            try o.withdraw(account) {
                paidOutEth += owed;
                hits[op]++;
            } catch {}
        } else {
            uint256 owed = o.owedTokens(account);
            try o.withdrawTokens(account) {
                paidOutTokens += owed;
                hits[op]++;
            } catch {}
        }
    }
}

contract OrdersInvariants is Test {
    OrdersHandler h;

    function setUp() public {
        h = new OrdersHandler();
    }

    function targetContracts() public view returns (address[] memory list) {
        list = new address[](1);
        list[0] = address(h);
    }

    function _check() internal view {
        Orders o = h.o();
        uint256[2] memory live;
        uint256[2] memory closed;
        for (uint256 i; i < h.count(); ++i) {
            (uint256 amount,, bool inToken, Orders.State s) = o.orders(h.payers(i), h.names(i));
            if (s == Orders.State.Paid) live[inToken ? 1 : 0] += amount;
            else closed[inToken ? 1 : 0] += amount;
        }
        uint256[2] memory owed;
        owed[0] = o.owedEth(TREASURY);
        owed[1] = o.owedTokens(TREASURY);
        for (uint256 i; i < 4; ++i) {
            owed[0] += o.owedEth(h.people(i));
            owed[1] += o.owedTokens(h.people(i));
        }
        eq(address(o).balance, live[0] + owed[0], "ETH held is what is open or owed");
        eq(h.t().balanceOf(address(o)), live[1] + owed[1], "tokens held are what is open or owed");
        eq(closed[0], owed[0] + h.paidOutEth(), "every closed ETH order is owed or paid out once");
        eq(closed[1], owed[1] + h.paidOutTokens(), "every closed token order is owed or paid out once");
    }

    function invariant_heldIsOpenOrOwed() public view {
        _check();
    }

    function test_handlerReachesEveryCall() public {
        for (uint256 i; i < 3000; ++i) {
            uint256 r = uint256(keccak256(abi.encode(i)));
            h.step(r, r >> 64, r >> 128, r >> 192);
        }
        for (uint256 op; op < 6; ++op) {
            yes(h.hits(op) > 2, "every call succeeded a few times");
        }
        _check();
    }
}
