// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {BadToken, BadTokenTest, Test} from "./Test.sol";
import {Controlled, IERC20, Moves} from "../src/Base.sol";
import {Token} from "../src/Token.sol";
import {Payouts} from "../src/Payouts.sol";

contract PayoutsTest is Test {
    Token t;
    Payouts p;
    bytes32 constant ID = "batch";
    address[] payees;
    uint256[] amounts;

    function setUp() public {
        vm.warp(START);
        t = newToken();
        p = this.make(t, TREASURY, OWNER, PROPOSER, APPROVER);
        give(t, address(p), 10_000);
        payees = [BUYER, SELLER];
        amounts = [uint256(300), 200];
    }

    /// External on purpose: a refused `new` placed directly in a test ends that test early.
    function make(IERC20 token, address treasury, address owner, address proposer, address approver)
        external
        returns (Payouts)
    {
        return new Payouts(token, treasury, owner, GUARDIAN, proposer, approver, 1000, 1500);
    }

    function _propose(bytes32 id) internal returns (bytes32 hash) {
        hash = p.batchHash(id, payees, amounts);
        vm.prank(PROPOSER);
        p.propose(id, hash);
    }

    function _approved(bytes32 id) internal returns (bytes32 hash) {
        hash = _propose(id);
        vm.prank(APPROVER);
        p.approve(id, hash);
    }

    function test_constructorRefusals() public {
        vm.expectRevert(Moves.NotAToken.selector);
        this.make(IERC20(STRANGER), TREASURY, OWNER, PROPOSER, APPROVER);
        vm.expectRevert(Payouts.BadTreasury.selector);
        this.make(t, address(0), OWNER, PROPOSER, APPROVER);
        vm.expectRevert(Payouts.BadTreasury.selector);
        this.make(t, address(t), OWNER, PROPOSER, APPROVER);
        vm.expectRevert(Controlled.ZeroAddress.selector);
        this.make(t, TREASURY, address(0), PROPOSER, APPROVER);
        vm.expectRevert(Controlled.ZeroAddress.selector);
        this.make(t, TREASURY, OWNER, address(0), APPROVER);
        vm.expectRevert(Controlled.ZeroAddress.selector);
        this.make(t, TREASURY, OWNER, PROPOSER, address(0));
        vm.expectRevert(Payouts.SameRole.selector);
        this.make(t, TREASURY, OWNER, PROPOSER, PROPOSER);
    }

    function test_fullPath() public {
        bytes32 hash = p.batchHash(ID, payees, amounts);
        vm.expectEmit(address(p));
        emit Payouts.BatchProposed(ID, hash, PROPOSER);
        vm.prank(PROPOSER);
        p.propose(ID, hash);
        vm.expectEmit(address(p));
        emit Payouts.BatchApproved(ID, hash, APPROVER);
        vm.prank(APPROVER);
        p.approve(ID, hash);
        vm.expectEmit(address(p));
        emit Payouts.BatchExecuted(ID, 500, 2);
        vm.expectEmit(address(p));
        emit Payouts.PayeePaid(ID, BUYER, 300);
        vm.expectEmit(address(p));
        emit Payouts.PayeePaid(ID, SELLER, 200);
        vm.prank(STRANGER);
        p.execute(ID, payees, amounts);
        eq(t.balanceOf(BUYER), 300, "first");
        eq(t.balanceOf(SELLER), 200, "second");
        eq(p.spentOnDay(START / 1 days), 500, "day total");
    }

    function test_neverPaysTwice() public {
        _approved(ID);
        p.execute(ID, payees, amounts);
        vm.expectRevert(Payouts.WrongState.selector);
        p.execute(ID, payees, amounts);
        bytes32 hash = p.batchHash(ID, payees, amounts);
        refuse(PROPOSER, Payouts.IdUsed.selector);
        p.propose(ID, hash);
        refuse(APPROVER, Payouts.WrongState.selector);
        p.approve(ID, hash);
        eq(t.balanceOf(BUYER), 300, "once");
    }

    function test_proposeRefusals() public {
        refuse(STRANGER, Controlled.NotAllowed.selector);
        p.propose(ID, "x");
        refuse(APPROVER, Controlled.NotAllowed.selector);
        p.propose(ID, "x");
        refuse(PROPOSER, Payouts.ZeroHash.selector);
        p.propose(ID, 0);
        _propose(ID);
        refuse(PROPOSER, Payouts.IdUsed.selector);
        p.propose(ID, "x");
    }

    function test_approveRefusals() public {
        refuse(APPROVER, Payouts.WrongState.selector);
        p.approve(ID, "x");
        bytes32 hash = _propose(ID);
        refuse(PROPOSER, Controlled.NotAllowed.selector);
        p.approve(ID, hash);
        refuse(OWNER, Controlled.NotAllowed.selector);
        p.approve(ID, hash);
        refuse(APPROVER, Payouts.WrongHash.selector);
        p.approve(ID, "x");
    }

    function test_executeNeedsApproval() public {
        vm.expectRevert(Payouts.WrongState.selector);
        p.execute(ID, payees, amounts);
        _propose(ID);
        vm.expectRevert(Payouts.WrongState.selector);
        p.execute(ID, payees, amounts);
    }

    function test_executeNeedsTheExactList() public {
        _approved(ID);
        amounts[0] = 301;
        vm.expectRevert(Payouts.WrongHash.selector);
        p.execute(ID, payees, amounts);
        amounts[0] = 300;
        payees[1] = STRANGER;
        vm.expectRevert(Payouts.WrongHash.selector);
        p.execute(ID, payees, amounts);
    }

    function test_hashCoversIdContractAndChain() public {
        bytes32 hash = p.batchHash(ID, payees, amounts);
        yes(hash != p.batchHash("other", payees, amounts), "id");
        Payouts q = this.make(t, TREASURY, OWNER, PROPOSER, APPROVER);
        yes(hash != q.batchHash(ID, payees, amounts), "contract");
        vm.chainId(999);
        yes(hash != p.batchHash(ID, payees, amounts), "chain");
    }

    function test_badLists() public {
        amounts.push(1);
        _approved("length");
        vm.expectRevert(Payouts.BadList.selector);
        p.execute("length", payees, amounts);

        payees = [SELLER, BUYER];
        amounts = [uint256(1), 1];
        _approved("order");
        vm.expectRevert(Payouts.PayeesNotSorted.selector);
        p.execute("order", payees, amounts);

        payees = [BUYER, BUYER];
        _approved("twice");
        vm.expectRevert(Payouts.PayeesNotSorted.selector);
        p.execute("twice", payees, amounts);

        payees = [address(0), BUYER];
        _approved("zero");
        vm.expectRevert(Payouts.PayeesNotSorted.selector);
        p.execute("zero", payees, amounts);

        payees = [BUYER, SELLER];
        amounts = [uint256(1), 0];
        _approved("nothing");
        vm.expectRevert(Payouts.ZeroAmount.selector);
        p.execute("nothing", payees, amounts);

        delete payees;
        delete amounts;
        _approved("empty");
        vm.expectRevert(Payouts.BadList.selector);
        p.execute("empty", payees, amounts);
    }

    function test_listLengthLimit() public {
        delete payees;
        delete amounts;
        for (uint160 i = 1; i <= 200; ++i) {
            payees.push(address(0xC000 + i));
            amounts.push(1);
        }
        _approved("200");
        p.execute("200", payees, amounts);
        payees.push(address(0xD000));
        amounts.push(1);
        _approved("201");
        vm.expectRevert(Payouts.BadList.selector);
        p.execute("201", payees, amounts);
    }

    function test_payingItselfIsRefused() public {
        payees = [address(p)];
        amounts = [uint256(5)];
        _approved(ID);
        vm.expectRevert(abi.encodeWithSelector(Moves.WrongAmount.selector, 5, 0));
        p.execute(ID, payees, amounts);
    }

    function test_batchCap() public {
        amounts = [uint256(900), 100];
        _approved("at");
        p.execute("at", payees, amounts);
        vm.warp(START + 1 days);
        amounts = [uint256(900), 101];
        _approved("over");
        vm.expectRevert(Payouts.OverBatchCap.selector);
        p.execute("over", payees, amounts);
    }

    function test_dayCap() public {
        amounts = [uint256(900), 100];
        _approved("one");
        _approved("two");
        p.execute("one", payees, amounts);
        vm.expectRevert(Payouts.OverDayCap.selector);
        p.execute("two", payees, amounts);
        amounts = [uint256(400), 100];
        _approved("three");
        p.execute("three", payees, amounts);
        vm.warp((START / 1 days + 1) * 1 days - 1);
        amounts = [uint256(900), 100];
        vm.expectRevert(Payouts.OverDayCap.selector);
        p.execute("two", payees, amounts);
        vm.warp((START / 1 days + 1) * 1 days);
        p.execute("two", payees, amounts);
    }

    function test_cancel() public {
        refuse(PROPOSER, Payouts.WrongState.selector);
        p.cancel(ID);
        _approved(ID);
        refuse(STRANGER, Controlled.NotAllowed.selector);
        p.cancel(ID);
        refuse(GUARDIAN, Controlled.NotAllowed.selector);
        p.cancel(ID);
        vm.expectEmit(address(p));
        emit Payouts.BatchCancelled(ID, APPROVER);
        vm.prank(APPROVER);
        p.cancel(ID);
        vm.expectRevert(Payouts.WrongState.selector);
        p.execute(ID, payees, amounts);
        refuse(PROPOSER, Payouts.IdUsed.selector);
        p.propose(ID, "x");
        _propose("b");
        vm.prank(PROPOSER);
        p.cancel("b");
        _propose("c");
        vm.prank(OWNER);
        p.cancel("c");
    }

    function test_roleChangeVoidsOldBatches() public {
        bytes32 hash = _propose("a");
        _approved("b");
        refuse(STRANGER, Controlled.NotAllowed.selector);
        p.setRoles(STRANGER, APPROVER2);
        refuse(OWNER, Payouts.SameRole.selector);
        p.setRoles(STRANGER, STRANGER);
        refuse(OWNER, Controlled.ZeroAddress.selector);
        p.setRoles(address(0), STRANGER);
        vm.expectEmit(address(p));
        emit Payouts.RolesSet(STRANGER, PROPOSER, 2);
        // The old proposer becomes the approver and must not approve their own batch.
        vm.prank(OWNER);
        p.setRoles(STRANGER, PROPOSER);
        refuse(PROPOSER, Payouts.RolesChanged.selector);
        p.approve("a", hash);
        vm.expectRevert(Payouts.RolesChanged.selector);
        p.execute("b", payees, amounts);
    }

    function test_setCaps() public {
        refuse(STRANGER, Controlled.NotAllowed.selector);
        p.setCaps(1, 1);
        _approved(ID);
        vm.expectEmit(address(p));
        emit Payouts.CapsSet(0, 0);
        vm.prank(OWNER);
        p.setCaps(0, 0);
        vm.expectRevert(Payouts.OverBatchCap.selector);
        p.execute(ID, payees, amounts);
    }

    function test_pause() public {
        bytes32 hash = _propose("a");
        _approved("b");
        refuse(STRANGER, Controlled.NotAllowed.selector);
        p.pause();
        refuse(OWNER, Controlled.NotPaused.selector);
        p.unpause();
        vm.expectEmit(address(p));
        emit Controlled.Paused(GUARDIAN);
        vm.prank(GUARDIAN);
        p.pause();
        refuse(GUARDIAN, Controlled.IsPaused.selector);
        p.pause();
        refuse(PROPOSER, Controlled.IsPaused.selector);
        p.propose("c", "x");
        refuse(APPROVER, Controlled.IsPaused.selector);
        p.approve("a", hash);
        vm.expectRevert(Controlled.IsPaused.selector);
        p.execute("b", payees, amounts);
        refuse(GUARDIAN, Controlled.NotAllowed.selector);
        p.unpause();
        vm.prank(OWNER);
        p.withdraw(1);
        vm.expectEmit(address(p));
        emit Controlled.Unpaused(OWNER);
        vm.prank(OWNER);
        p.unpause();
        p.execute("b", payees, amounts);
        vm.prank(OWNER);
        p.pause();
        yes(p.paused(), "owner can pause");
    }

    function test_guardianCanOnlyPause() public {
        vm.startPrank(GUARDIAN);
        vm.expectRevert(Controlled.NotAllowed.selector);
        p.withdraw(1);
        vm.expectRevert(Controlled.NotAllowed.selector);
        p.setCaps(1, 1);
        vm.expectRevert(Controlled.NotAllowed.selector);
        p.setRoles(STRANGER, GUARDIAN);
        vm.expectRevert(Controlled.NotAllowed.selector);
        p.setGuardian(STRANGER);
        vm.expectRevert(Controlled.NotAllowed.selector);
        p.transferOwnership(GUARDIAN);
        vm.stopPrank();
    }

    function test_setGuardian() public {
        vm.expectEmit(address(p));
        emit Controlled.GuardianChanged(GUARDIAN, STRANGER);
        vm.prank(OWNER);
        p.setGuardian(STRANGER);
        refuse(GUARDIAN, Controlled.NotAllowed.selector);
        p.pause();
        vm.prank(STRANGER);
        p.pause();
    }

    function test_withdraw() public {
        refuse(STRANGER, Controlled.NotAllowed.selector);
        p.withdraw(1);
        refuse(OWNER, Payouts.ZeroAmount.selector);
        p.withdraw(0);
        refuse(OWNER, Token.BalanceTooLow.selector);
        p.withdraw(10_001);
        vm.expectEmit(address(p));
        emit Payouts.Withdrawn(TREASURY, 10_000);
        vm.prank(OWNER);
        p.withdraw(10_000);
        eq(t.balanceOf(TREASURY), 10_000, "treasury");
    }

    function test_ownershipTakesTwoSteps() public {
        refuse(STRANGER, Controlled.NotAllowed.selector);
        p.transferOwnership(STRANGER);
        refuse(address(0), Controlled.NotAllowed.selector);
        p.transferOwnership(STRANGER);
        vm.expectEmit(address(p));
        emit Controlled.OwnerOffered(OWNER, BUYER);
        vm.prank(OWNER);
        p.transferOwnership(BUYER);
        eq(p.owner(), OWNER, "not yet");
        refuse(STRANGER, Controlled.NotAllowed.selector);
        p.acceptOwnership();
        vm.prank(OWNER);
        p.transferOwnership(address(0));
        refuse(BUYER, Controlled.NotAllowed.selector);
        p.acceptOwnership();
        vm.prank(OWNER);
        p.transferOwnership(BUYER);
        vm.expectEmit(address(p));
        emit Controlled.OwnerChanged(OWNER, BUYER);
        vm.prank(BUYER);
        p.acceptOwnership();
        eq(p.owner(), BUYER, "new owner");
        eq(p.pendingOwner(), address(0), "offer cleared");
        refuse(OWNER, Controlled.NotAllowed.selector);
        p.withdraw(1);
    }

    function testFuzz_paysExactAmountsWithinCaps(uint256 a, uint256 b) public {
        a = bound(a, 1, 1200);
        b = bound(b, 1, 1200);
        amounts = [a, b];
        _approved(ID);
        bool over = a + b > 1000;
        if (over) vm.expectRevert(Payouts.OverBatchCap.selector);
        p.execute(ID, payees, amounts);
        eq(t.balanceOf(BUYER), over ? 0 : a, "a");
        eq(t.balanceOf(SELLER), over ? 0 : b, "b");
        eq(t.balanceOf(address(p)), over ? 10_000 : 10_000 - a - b, "rest");
    }
}

contract PayoutsBadTokenTest is BadTokenTest {
    Payouts p;
    address[] payees;
    uint256[] amounts;

    function setUp() public {
        vm.warp(START);
        bad = new BadToken(HOLDER, 10_000);
        p = new Payouts(IERC20(address(bad)), TREASURY, OWNER, GUARDIAN, PROPOSER, APPROVER, 1000, 1500);
        vm.prank(HOLDER);
        bad.transfer(address(p), 10_000);
        payees = [BUYER, SELLER];
        amounts = [uint256(300), 200];
        bytes32 hash = p.batchHash("a", payees, amounts);
        vm.prank(PROPOSER);
        p.propose("a", hash);
        vm.prank(APPROVER);
        p.approve("a", hash);
    }

    function test_returnsNothingWorks() public {
        bad.set(BadToken.Mode.ReturnsNothing);
        p.execute("a", payees, amounts);
        eq(bad.balanceOf(SELLER), 200, "paid");
    }

    function test_badTokensAreRefusedAndTheBatchStaysOpen() public {
        bad.set(BadToken.Mode.ReturnsFalse);
        vm.expectRevert(Moves.TransferFailed.selector);
        p.execute("a", payees, amounts);
        bad.set(BadToken.Mode.TakesFee);
        vm.expectRevert(abi.encodeWithSelector(Moves.WrongAmount.selector, 300, 299));
        p.execute("a", payees, amounts);
        bad.block_(SELLER);
        vm.expectRevert(Moves.TransferFailed.selector);
        p.execute("a", payees, amounts);
        eq(bad.balanceOf(BUYER), 0, "all or nothing");
        eq(p.spentOnDay(START / 1 days), 0, "cap not used");
        bad.set(BadToken.Mode.Good);
        p.execute("a", payees, amounts);
        eq(bad.balanceOf(BUYER), 300, "paid later");
    }

    function test_reentryIsStopped() public {
        bad.reenter(address(p), abi.encodeCall(p.execute, ("a", payees, amounts)));
        p.execute("a", payees, amounts);
        stoppedReentry();
        eq(bad.balanceOf(BUYER), 300, "once");
        bad.reenter(address(p), abi.encodeCall(p.withdraw, (1)));
        vm.prank(OWNER);
        p.withdraw(1);
        stoppedReentry();
    }
}

contract PayoutsHandler is Test {
    Token public t;
    Payouts public p;
    uint256 public paid;
    uint256 public withdrawn;
    uint256 public executions;
    uint256 public repeats;
    bool public overCap;
    mapping(uint256 id => uint256) public timesPaid;
    uint256 now_ = START;

    constructor() {
        vm.warp(START);
        t = newToken();
        p = new Payouts(t, TREASURY, OWNER, GUARDIAN, PROPOSER, APPROVER, 1000, 1500);
        give(t, address(p), 100_000);
    }

    function _list(uint256 id) private pure returns (address[] memory payees, uint256[] memory amounts) {
        payees = new address[](2);
        amounts = new uint256[](2);
        payees[0] = BUYER;
        payees[1] = SELLER;
        amounts[0] = 1 + id * 37 % 600;
        amounts[1] = 1 + id * 91 % 600;
    }

    /// Few ids, so the same batch is tried many times.
    function step(uint256 op, uint256 id, uint256 seconds_) external {
        id = id % 16;
        op = op % 6;
        now_ += bound(seconds_, 0, 12 hours);
        vm.warp(now_);
        (address[] memory payees, uint256[] memory amounts) = _list(id);
        bytes32 hash = p.batchHash(bytes32(id), payees, amounts);
        if (op == 0) {
            vm.prank(PROPOSER);
            try p.propose(bytes32(id), hash) {} catch {}
        } else if (op == 1) {
            vm.prank(APPROVER);
            try p.approve(bytes32(id), hash) {} catch {}
        } else if (op == 2 && id == 15) {
            vm.prank(OWNER);
            try p.cancel(bytes32(id)) {} catch {}
        } else if (op == 3 && id == 14) {
            vm.prank(OWNER);
            p.withdraw(1);
            ++withdrawn;
        } else {
            if (timesPaid[id] != 0) ++repeats;
            try p.execute(bytes32(id), payees, amounts) {
                ++executions;
                ++timesPaid[id];
                paid += amounts[0] + amounts[1];
            } catch {}
            if (p.spentOnDay(now_ / 1 days) > 1500) overCap = true;
        }
    }
}

contract PayoutsInvariants is Test {
    PayoutsHandler h;

    function setUp() public {
        h = new PayoutsHandler();
    }

    function targetContracts() public view returns (address[] memory list) {
        list = new address[](1);
        list[0] = address(h);
    }

    function invariant_noBatchPaysTwice() public view {
        for (uint256 i; i < 16; ++i) {
            yes(h.timesPaid(i) <= 1, "paid twice");
        }
        yes(!h.overCap(), "day cap");
    }

    function invariant_moneyAddsUp() public view {
        Token t = h.t();
        eq(t.balanceOf(BUYER) + t.balanceOf(SELLER), h.paid(), "payees");
        eq(t.balanceOf(TREASURY), h.withdrawn(), "treasury");
        eq(t.balanceOf(address(h.p())), 100_000 - h.paid() - h.withdrawn(), "contract");
    }

    /// Shows that the invariants above are tested on runs that really pay.
    function test_handlerReachesPayments() public {
        for (uint256 i; i < 600; ++i) {
            uint256 r = uint256(keccak256(abi.encode(i)));
            h.step(r, r >> 64, r >> 128);
        }
        yes(h.executions() > 5, "executions");
        yes(h.repeats() > 5, "repeats");
        yes(h.withdrawn() > 0, "withdrawals");
    }
}
