// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {BadToken, BadTokenTest, Test} from "./Test.sol";
import {IERC20, Moves} from "../src/Base.sol";
import {Token} from "../src/Token.sol";
import {Escrow} from "../src/Escrow.sol";

contract EscrowTest is Test {
    Token t;
    Escrow e;
    bytes32 id;
    bytes32 constant ORDER = "order";
    uint256 constant DEADLINE = START + 10 days;
    uint256 constant REVIEW = 3 days;
    uint256 constant DECIDE = 30 days;

    function setUp() public {
        vm.warp(START);
        t = newToken();
        e = new Escrow(t, ARBITER, REVIEW, DECIDE);
        give(t, BUYER, 1000);
        vm.prank(BUYER);
        t.approve(address(e), type(uint256).max);
        id = e.jobId(BUYER, ORDER);
    }

    function _open() internal {
        vm.prank(BUYER);
        e.open(ORDER, SELLER, 101, DEADLINE, "payload");
    }

    function _deliver() internal {
        _open();
        vm.prank(SELLER);
        e.deliver(id, "result");
    }

    function _dispute() internal {
        _deliver();
        vm.prank(BUYER);
        e.dispute(id, "evidence");
    }

    function _state() internal view returns (Escrow.State s) {
        (,,,,,,, s) = e.jobs(id);
    }

    /// The job is over, the credits are right and no path can end it again.
    function _closed(uint256 toBuyer, uint256 toSeller) internal {
        yes(_state() == Escrow.State.Closed, "closed");
        eq(e.owed(BUYER), toBuyer, "buyer owed");
        eq(e.owed(SELLER), toSeller, "seller owed");
        for (uint256 i; i < 2; ++i) {
            bytes4 err = Escrow.WrongState.selector;
            refuse(BUYER, err);
            e.release(id);
            refuse(SELLER, err);
            e.refund(id);
            refuse(SELLER, err);
            e.deliver(id, "x");
            refuse(BUYER, err);
            e.dispute(id, "x");
            refuse(ARBITER, err);
            e.decide(id, 1, "x");
            vm.expectRevert(err);
            e.claim(id);
            vm.expectRevert(err);
            e.refundLate(id);
            vm.expectRevert(err);
            e.settleSilent(id);
            vm.warp(block.timestamp + 300 days);
        }
        if (toBuyer != 0) e.withdraw(BUYER);
        if (toSeller != 0) e.withdraw(SELLER);
        eq(t.balanceOf(BUYER), 1000 - 101 + toBuyer, "buyer got");
        eq(t.balanceOf(SELLER), toSeller, "seller got");
        eq(t.balanceOf(address(e)), 0, "nothing left");
        vm.expectRevert(Escrow.NothingOwed.selector);
        e.withdraw(SELLER);
        vm.expectRevert(Escrow.NothingOwed.selector);
        e.withdraw(BUYER);
    }

    function _expectClosed(Escrow.Outcome outcome, uint256 toBuyer, uint256 toSeller) internal {
        vm.expectEmit(address(e));
        emit Escrow.JobClosed(id, outcome, toBuyer, toSeller);
    }

    /// External on purpose: a refused `new` placed directly in a test ends that test early.
    function make(IERC20 token, address arbiter, uint256 review, uint256 decide) external {
        new Escrow(token, arbiter, review, decide);
    }

    function test_constructorRefusals() public {
        vm.expectRevert(Moves.NotAToken.selector);
        this.make(IERC20(STRANGER), ARBITER, 1, 1);
        vm.expectRevert(Escrow.ZeroAddress.selector);
        this.make(t, address(0), 1, 1);
        vm.expectRevert(Escrow.BadWindow.selector);
        this.make(t, ARBITER, 0, 1);
        vm.expectRevert(Escrow.BadWindow.selector);
        this.make(t, ARBITER, 1, 0);
        vm.expectRevert(Escrow.BadWindow.selector);
        this.make(t, ARBITER, 180 days + 1, 1);
        vm.expectRevert(Escrow.BadWindow.selector);
        this.make(t, ARBITER, 1, 180 days + 1);
    }

    function test_open() public {
        vm.expectEmit(address(e));
        emit Escrow.JobOpened(id, BUYER, SELLER, ORDER, 101, DEADLINE, "payload");
        _open();
        (address buyer, address seller, uint256 amount, uint256 deadline,,,,) = e.jobs(id);
        eq(buyer, BUYER, "buyer");
        eq(seller, SELLER, "seller");
        eq(amount, 101, "amount");
        eq(deadline, DEADLINE, "deadline");
        (,,,, bytes32 payload, bytes32 result, uint256 ends,) = e.jobs(id);
        eq(payload, "payload", "payload");
        eq(result, 0, "result");
        eq(ends, 0, "window");
        eq(t.balanceOf(address(e)), 101, "held");
    }

    function test_openRefusals() public {
        vm.startPrank(BUYER);
        vm.expectRevert(Escrow.ZeroAddress.selector);
        e.open(ORDER, address(0), 1, DEADLINE, "p");
        vm.expectRevert(Escrow.BadParty.selector);
        e.open(ORDER, BUYER, 1, DEADLINE, "p");
        vm.expectRevert(Escrow.BadParty.selector);
        e.open(ORDER, address(e), 1, DEADLINE, "p");
        vm.expectRevert(Escrow.BadParty.selector);
        e.open(ORDER, ARBITER, 1, DEADLINE, "p");
        vm.expectRevert(Escrow.ZeroAmount.selector);
        e.open(ORDER, SELLER, 0, DEADLINE, "p");
        vm.expectRevert(Escrow.ZeroHash.selector);
        e.open(ORDER, SELLER, 1, DEADLINE, 0);
        vm.expectRevert(Escrow.BadDeadline.selector);
        e.open(ORDER, SELLER, 1, START, "p");
        vm.expectRevert(Escrow.BadDeadline.selector);
        e.open(ORDER, SELLER, 1, START + 365 days + 1, "p");
        vm.expectRevert(Token.BalanceTooLow.selector);
        e.open(ORDER, SELLER, 1001, DEADLINE, "p");
        vm.stopPrank();
        refuse(ARBITER, Escrow.BadParty.selector);
        e.open(ORDER, SELLER, 1, DEADLINE, "p");
        _open();
        refuse(BUYER, Escrow.JobExists.selector);
        e.open(ORDER, SELLER, 1, DEADLINE, "p");
    }

    function test_unknownJob() public {
        bytes4 err = Escrow.WrongState.selector;
        refuse(BUYER, err);
        e.release(id);
        refuse(SELLER, err);
        e.refund(id);
        refuse(SELLER, err);
        e.deliver(id, "x");
        vm.expectRevert(err);
        e.refundLate(id);
        vm.expectRevert(err);
        e.claim(id);
        refuse(BUYER, err);
        e.dispute(id, "x");
        refuse(ARBITER, err);
        e.decide(id, 0, "x");
        vm.expectRevert(err);
        e.settleSilent(id);
    }

    function test_releaseWhenOpen() public {
        _open();
        refuse(SELLER, Escrow.NotAllowed.selector);
        e.release(id);
        refuse(ARBITER, Escrow.NotAllowed.selector);
        e.release(id);
        _expectClosed(Escrow.Outcome.Released, 0, 101);
        vm.prank(BUYER);
        e.release(id);
        _closed(0, 101);
    }

    function test_releaseWhenDelivered() public {
        _deliver();
        vm.prank(BUYER);
        e.release(id);
        _closed(0, 101);
    }

    function test_releaseWhenDisputed() public {
        _dispute();
        vm.prank(BUYER);
        e.release(id);
        _closed(0, 101);
    }

    function test_refundWhenOpen() public {
        _open();
        refuse(BUYER, Escrow.NotAllowed.selector);
        e.refund(id);
        refuse(ARBITER, Escrow.NotAllowed.selector);
        e.refund(id);
        _expectClosed(Escrow.Outcome.RefundedBySeller, 101, 0);
        vm.prank(SELLER);
        e.refund(id);
        _closed(101, 0);
    }

    function test_refundWhenDisputed() public {
        _dispute();
        vm.prank(SELLER);
        e.refund(id);
        _closed(101, 0);
    }

    function test_deliver() public {
        _open();
        refuse(BUYER, Escrow.NotAllowed.selector);
        e.deliver(id, "result");
        refuse(SELLER, Escrow.ZeroHash.selector);
        e.deliver(id, 0);
        vm.warp(DEADLINE);
        vm.expectEmit(address(e));
        emit Escrow.JobDelivered(id, "result", DEADLINE + REVIEW);
        vm.prank(SELLER);
        e.deliver(id, "result");
        refuse(SELLER, Escrow.WrongState.selector);
        e.deliver(id, "again");
        vm.warp(DEADLINE + 1);
        vm.expectRevert(Escrow.WrongState.selector);
        e.refundLate(id);
    }

    function test_lateDeliveryRefused() public {
        _open();
        vm.warp(DEADLINE + 1);
        refuse(SELLER, Escrow.TooLate.selector);
        e.deliver(id, "result");
    }

    function test_refundLate() public {
        _open();
        vm.warp(DEADLINE);
        vm.expectRevert(Escrow.TooEarly.selector);
        e.refundLate(id);
        vm.warp(DEADLINE + 1);
        _expectClosed(Escrow.Outcome.RefundedLate, 101, 0);
        vm.prank(STRANGER);
        e.refundLate(id);
        _closed(101, 0);
    }

    function test_claimAfterReview() public {
        _open();
        vm.expectRevert(Escrow.WrongState.selector);
        e.claim(id);
        vm.prank(SELLER);
        e.deliver(id, "result");
        vm.warp(START + REVIEW);
        refuse(SELLER, Escrow.TooEarly.selector);
        e.claim(id);
        vm.warp(START + REVIEW + 1);
        _expectClosed(Escrow.Outcome.ClaimedBySeller, 0, 101);
        vm.prank(STRANGER);
        e.claim(id);
        _closed(0, 101);
    }

    function test_dispute() public {
        _open();
        refuse(BUYER, Escrow.WrongState.selector);
        e.dispute(id, "evidence");
        vm.prank(SELLER);
        e.deliver(id, "result");
        refuse(SELLER, Escrow.NotAllowed.selector);
        e.dispute(id, "evidence");
        refuse(BUYER, Escrow.ZeroHash.selector);
        e.dispute(id, 0);
        vm.warp(START + REVIEW + 1);
        refuse(BUYER, Escrow.TooLate.selector);
        e.dispute(id, "evidence");
        vm.warp(START + REVIEW);
        vm.expectEmit(address(e));
        emit Escrow.JobDisputed(id, "evidence", START + REVIEW + DECIDE);
        vm.prank(BUYER);
        e.dispute(id, "evidence");
        vm.warp(START + REVIEW + 1);
        vm.expectRevert(Escrow.WrongState.selector);
        e.claim(id);
    }

    function test_decide() public {
        _deliver();
        refuse(ARBITER, Escrow.WrongState.selector);
        e.decide(id, 40, "reason");
        vm.prank(BUYER);
        e.dispute(id, "evidence");
        refuse(BUYER, Escrow.NotAllowed.selector);
        e.decide(id, 0, "reason");
        refuse(SELLER, Escrow.NotAllowed.selector);
        e.decide(id, 101, "reason");
        refuse(ARBITER, Escrow.OverAmount.selector);
        e.decide(id, 102, "reason");
        refuse(ARBITER, Escrow.ZeroHash.selector);
        e.decide(id, 40, 0);
        vm.warp(START + DECIDE + 1);
        refuse(ARBITER, Escrow.TooLate.selector);
        e.decide(id, 40, "reason");
        vm.warp(START + DECIDE);
        vm.expectEmit(address(e));
        emit Escrow.DisputeDecided(id, "reason");
        _expectClosed(Escrow.Outcome.Decided, 61, 40);
        vm.prank(ARBITER);
        e.decide(id, 40, "reason");
        _closed(61, 40);
    }

    function test_silentArbiter() public {
        _dispute();
        vm.warp(START + DECIDE);
        vm.expectRevert(Escrow.TooEarly.selector);
        e.settleSilent(id);
        vm.warp(START + DECIDE + 1);
        _expectClosed(Escrow.Outcome.ArbiterSilent, 51, 50);
        vm.prank(STRANGER);
        e.settleSilent(id);
        _closed(51, 50);
    }

    function test_withdraw() public {
        _open();
        vm.prank(BUYER);
        e.release(id);
        vm.expectEmit(address(e));
        emit Escrow.Withdrawn(SELLER, 101);
        vm.prank(STRANGER);
        e.withdraw(SELLER);
        eq(t.balanceOf(SELLER), 101, "goes to the seller only");
        eq(t.balanceOf(STRANGER), 0, "not to the caller");
    }

    function testFuzz_splitAddsUp(uint256 amount, uint256 toSeller) public {
        amount = bound(amount, 1, 1000);
        toSeller = bound(toSeller, 0, 1200);
        vm.prank(BUYER);
        e.open(ORDER, SELLER, amount, DEADLINE, "p");
        vm.prank(SELLER);
        e.deliver(id, "r");
        vm.prank(BUYER);
        e.dispute(id, "x");
        bool over = toSeller > amount;
        if (over) vm.expectRevert(Escrow.OverAmount.selector);
        vm.prank(ARBITER);
        e.decide(id, toSeller, "why");
        eq(e.owed(SELLER), over ? 0 : toSeller, "seller");
        eq(e.owed(BUYER), over ? 0 : amount - toSeller, "buyer");
    }

    /// Whatever the timing, a job nobody else touches always ends and pays out in full.
    function testFuzz_neverStuck(uint256 amount, uint256 deadline, uint8 stage, uint256 wait) public {
        amount = bound(amount, 1, 1000);
        deadline = bound(deadline, START + 1, START + 365 days);
        stage = uint8(bound(stage, 0, 2));
        vm.prank(BUYER);
        e.open(ORDER, SELLER, amount, deadline, "p");
        if (stage > 0) {
            vm.warp(bound(wait, START, deadline));
            vm.prank(SELLER);
            e.deliver(id, "r");
        }
        if (stage > 1) {
            vm.warp(block.timestamp + wait % (REVIEW + 1));
            vm.prank(BUYER);
            e.dispute(id, "x");
        }
        vm.warp(START + 365 days + REVIEW + DECIDE + 1);
        if (stage == 0) e.refundLate(id);
        if (stage == 1) e.claim(id);
        if (stage == 2) e.settleSilent(id);
        eq(e.owed(BUYER) + e.owed(SELLER), amount, "all credited");
    }
}

contract EscrowBadTokenTest is BadTokenTest {
    Escrow e;
    bytes32 id;

    function setUp() public {
        vm.warp(START);
        bad = new BadToken(BUYER, 1000);
        e = new Escrow(IERC20(address(bad)), ARBITER, 1 days, 1 days);
        vm.prank(BUYER);
        bad.approve(address(e), 1000);
        id = e.jobId(BUYER, "a");
    }

    function _open() internal {
        vm.prank(BUYER);
        e.open("a", SELLER, 100, START + 1, "p");
    }

    function test_returnsNothingWorks() public {
        bad.set(BadToken.Mode.ReturnsNothing);
        _open();
        vm.prank(BUYER);
        e.release(id);
        e.withdraw(SELLER);
        eq(bad.balanceOf(SELLER), 100, "paid");
    }

    function test_openRefusesBadTokens() public {
        bad.set(BadToken.Mode.ReturnsFalse);
        refuse(BUYER, Moves.TransferFailed.selector);
        e.open("a", SELLER, 100, START + 1, "p");
        bad.set(BadToken.Mode.TakesFee);
        refuseAmount(BUYER, 100, 99);
        e.open("a", SELLER, 100, START + 1, "p");
        bad.set(BadToken.Mode.MovesNothing);
        refuseAmount(BUYER, 100, 0);
        e.open("a", SELLER, 100, START + 1, "p");
    }

    function test_failedWithdrawalKeepsTheDebt() public {
        _open();
        vm.prank(BUYER);
        e.release(id);
        bad.set(BadToken.Mode.ReturnsFalse);
        vm.expectRevert(Moves.TransferFailed.selector);
        e.withdraw(SELLER);
        bad.set(BadToken.Mode.TakesExtra);
        vm.expectRevert();
        e.withdraw(SELLER);
        eq(e.owed(SELLER), 100, "still owed");
        bad.set(BadToken.Mode.Good);
        e.withdraw(SELLER);
        eq(bad.balanceOf(SELLER), 100, "paid later");
    }

    function test_blockedSellerCannotBlockTheBuyer() public {
        _open();
        vm.prank(SELLER);
        e.deliver(id, "r");
        vm.prank(BUYER);
        e.dispute(id, "x");
        bad.block_(SELLER);
        vm.prank(ARBITER);
        e.decide(id, 30, "why");
        e.withdraw(BUYER);
        eq(bad.balanceOf(BUYER), 970, "buyer paid");
        vm.expectRevert(Moves.TransferFailed.selector);
        e.withdraw(SELLER);
    }

    function test_reentryIsStopped() public {
        bad.reenter(address(e), abi.encodeCall(e.open, ("b", SELLER, 1, START + 1, "p")));
        _open();
        stoppedReentry();
        vm.prank(BUYER);
        e.release(id);
        bad.reenter(address(e), abi.encodeCall(e.withdraw, (SELLER)));
        e.withdraw(SELLER);
        stoppedReentry();
        eq(bad.balanceOf(SELLER), 100, "once");
    }
}

contract EscrowHandler is Test {
    Token public t;
    Escrow public e;
    bytes32[] public ids;
    mapping(bytes32 id => uint256) public credited;
    uint256[10] public hits;
    address[4] people = [address(0xE1), address(0xE2), address(0xE3), address(0xE4)];
    uint256 now_ = START;

    constructor() {
        vm.warp(START);
        t = newToken();
        e = new Escrow(t, ARBITER, 3 days, 4 days);
        for (uint256 i; i < 4; ++i) {
            give(t, people[i], 1000 ether);
            vm.prank(people[i]);
            t.approve(address(e), type(uint256).max);
        }
    }

    function count() external view returns (uint256) {
        return ids.length;
    }

    function totalOwed() public view returns (uint256 sum) {
        for (uint256 i; i < 4; ++i) {
            sum += e.owed(people[i]);
        }
    }

    /// Mostly the right caller, sometimes a wrong one. Refused calls are fine.
    function step(uint256 op, uint256 pick, uint256 value, uint256 seconds_) external {
        op = op % 10;
        now_ += bound(seconds_, 0, 4 hours);
        vm.warp(now_);
        if (op == 0) _open(pick, value);
        else if (op == 1) _withdraw(people[pick % 4]);
        else if (ids.length != 0) _onJob(op, pick, value);
    }

    function _open(uint256 pick, uint256 value) private {
        address seller = people[(pick >> 8) % 4];
        uint256 deadline = now_ + 1 + value % 4 days;
        vm.prank(people[pick % 4]);
        try e.open(bytes32(pick % 4096), seller, bound(value, 1, 10 ether), deadline, "p") returns (bytes32 id) {
            ids.push(id);
            ++hits[0];
        } catch {}
    }

    function _withdraw(address account) private {
        try e.withdraw(account) {
            ++hits[1];
        } catch {}
    }

    function _onJob(uint256 op, uint256 pick, uint256 value) private {
        // Early endings are made rarer, so that jobs get as far as a dispute.
        if ((op == 2 || op == 3) && value % 15 != 0) return;
        bytes32 id = _pick(pick);
        (address buyer, address seller, uint256 held,,,,,) = e.jobs(id);
        address by = people[pick % 4];
        if (value % 7 != 0) {
            if (op == 2 || op == 6) by = buyer;
            if (op == 3 || op == 4) by = seller;
            if (op == 8) by = ARBITER;
        }
        bytes memory data;
        if (op == 2) data = abi.encodeCall(e.release, (id));
        if (op == 3) data = abi.encodeCall(e.refund, (id));
        if (op == 4) data = abi.encodeCall(e.deliver, (id, "r"));
        if (op == 5) data = abi.encodeCall(e.refundLate, (id));
        if (op == 6) data = abi.encodeCall(e.dispute, (id, "x"));
        if (op == 7) data = abi.encodeCall(e.claim, (id));
        if (op == 8) data = abi.encodeCall(e.decide, (id, value % (held + 2), "w"));
        if (op == 9) data = abi.encodeCall(e.settleSilent, (id));
        _act(op, id, by, data);
    }

    /// Mostly a recent live job, sometimes any job.
    function _pick(uint256 pick) private view returns (bytes32 id) {
        uint256 n = ids.length;
        if (pick % 5 == 0) return ids[(pick >> 8) % n];
        uint256 start = (pick >> 8) % 4;
        for (uint256 i = start; i < start + 8; ++i) {
            id = ids[n - 1 - i % n];
            (,,,,,,, Escrow.State s) = e.jobs(id);
            if (s != Escrow.State.Closed) return id;
        }
    }

    function _act(uint256 op, bytes32 id, address by, bytes memory data) private {
        uint256 before = totalOwed();
        vm.prank(by);
        (bool ok,) = address(e).call(data);
        if (ok) ++hits[op];
        credited[id] += totalOwed() - before;
    }
}

contract EscrowInvariants is Test {
    EscrowHandler h;

    function setUp() public {
        h = new EscrowHandler();
    }

    function targetContracts() public view returns (address[] memory list) {
        list = new address[](1);
        list[0] = address(h);
    }

    function _check() internal view {
        Escrow e = h.e();
        uint256 live;
        for (uint256 i; i < h.count(); ++i) {
            bytes32 id = h.ids(i);
            (,, uint256 amount,,,,, Escrow.State s) = e.jobs(id);
            if (s == Escrow.State.Closed) {
                eq(h.credited(id), amount, "closed job credited once, in full");
            } else {
                eq(h.credited(id), 0, "live job credited nothing");
                live += amount;
            }
        }
        eq(h.t().balanceOf(address(e)), live + h.totalOwed(), "balance is what is owed");
    }

    function invariant_balanceIsWhatIsOwed() public view {
        _check();
    }

    function test_handlerReachesEveryCall() public {
        for (uint256 i; i < 3000; ++i) {
            uint256 r = uint256(keccak256(abi.encode(i)));
            h.step(r, r >> 64, r >> 128, r >> 192);
        }
        for (uint256 op; op < 10; ++op) {
            yes(h.hits(op) > 2, "every call succeeded a few times");
        }
        _check();
    }
}
