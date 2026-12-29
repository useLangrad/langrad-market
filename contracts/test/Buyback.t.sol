// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {BadToken, BadTokenTest, Test} from "./Test.sol";
import {Controlled, Moves} from "../src/Base.sol";
import {Token} from "../src/Token.sol";
import {Buyback, IBurnable} from "../src/Buyback.sol";

abstract contract BuybackSetup is Test {
    Buyback b;
    uint256 constant PERIOD = 202612;
    uint256 constant DELAY = 2 days;

    /// External on purpose: a refused `new` placed directly in a test ends that test early.
    function make(address token, address owner, address proposer, address a, address b_, uint256 delay)
        external
        returns (Buyback)
    {
        return new Buyback(IBurnable(token), owner, GUARDIAN, proposer, a, b_, delay, 1000, 500);
    }

    function _enable() internal {
        vm.prank(OWNER);
        b.setEnabled(true);
    }

    function _propose(uint256 period, uint256 burnAmount) internal {
        vm.prank(PROPOSER);
        b.propose(period, 800, 900, burnAmount, "evidence");
    }

    function _approveBoth(uint256 period) internal {
        vm.prank(APPROVER);
        b.approve(period);
        vm.prank(APPROVER2);
        b.approve(period);
    }

    function _ready(uint256 period, uint256 burnAmount) internal {
        _propose(period, burnAmount);
        _approveBoth(period);
        vm.warp(block.timestamp + DELAY);
    }
}

contract BuybackTest is BuybackSetup {
    Token t;

    function setUp() public {
        vm.warp(START);
        t = newToken();
        b = this.make(address(t), OWNER, PROPOSER, APPROVER, APPROVER2, DELAY);
        give(t, address(b), 1000);
    }

    function test_constructorRefusals() public {
        vm.expectRevert(Moves.NotAToken.selector);
        this.make(STRANGER, OWNER, PROPOSER, APPROVER, APPROVER2, DELAY);
        vm.expectRevert(Controlled.ZeroAddress.selector);
        this.make(address(t), address(0), PROPOSER, APPROVER, APPROVER2, DELAY);
        vm.expectRevert(Buyback.BadDelay.selector);
        this.make(address(t), OWNER, PROPOSER, APPROVER, APPROVER2, 1 days - 1);
        vm.expectRevert(Buyback.BadDelay.selector);
        this.make(address(t), OWNER, PROPOSER, APPROVER, APPROVER2, 30 days + 1);
    }

    function test_rolesMustDiffer() public {
        address[3][6] memory bad = [
            [address(0), APPROVER, APPROVER2],
            [PROPOSER, address(0), APPROVER2],
            [PROPOSER, APPROVER, address(0)],
            [PROPOSER, PROPOSER, APPROVER2],
            [PROPOSER, APPROVER, PROPOSER],
            [PROPOSER, APPROVER, APPROVER]
        ];
        for (uint256 i; i < 6; ++i) {
            refuse(OWNER, i < 3 ? Controlled.ZeroAddress.selector : Buyback.SameRole.selector);
            b.setRoles(bad[i][0], bad[i][1], bad[i][2]);
        }
        refuse(STRANGER, Controlled.NotAllowed.selector);
        b.setRoles(STRANGER, APPROVER, APPROVER2);
    }

    function test_disabledOnDeployment() public {
        yes(!b.enabled(), "off");
        refuse(PROPOSER, Buyback.Disabled.selector);
        b.propose(PERIOD, 1, 1, 1, "e");
        refuse(APPROVER, Buyback.Disabled.selector);
        b.approve(PERIOD);
        vm.expectRevert(Buyback.Disabled.selector);
        b.execute(PERIOD);
        refuse(PROPOSER, Controlled.NotAllowed.selector);
        b.setEnabled(true);
        refuse(OWNER, Buyback.NoChange.selector);
        b.setEnabled(false);
        vm.expectEmit(address(b));
        emit Buyback.EnabledSet(true);
        _enable();
        yes(b.enabled(), "on");
    }

    function test_fullPath() public {
        _enable();
        vm.expectEmit(address(b));
        emit Buyback.ProposalCreated(PERIOD, 800, 900, 400, "evidence");
        _propose(PERIOD, 400);
        vm.expectEmit(address(b));
        emit Buyback.ProposalApproved(PERIOD, APPROVER2, 1);
        vm.prank(APPROVER2);
        b.approve(PERIOD);
        vm.expectEmit(address(b));
        emit Buyback.ProposalApproved(PERIOD, APPROVER, 2);
        vm.expectEmit(address(b));
        emit Buyback.ProposalReady(PERIOD, START + DELAY, START + DELAY + 30 days);
        vm.prank(APPROVER);
        b.approve(PERIOD);
        vm.warp(START + DELAY - 1);
        vm.expectRevert(Buyback.TooEarly.selector);
        b.execute(PERIOD);
        vm.warp(START + DELAY);
        vm.expectEmit(address(b));
        emit Buyback.Burned(PERIOD, 400, SUPPLY, SUPPLY - 400);
        vm.prank(STRANGER);
        b.execute(PERIOD);
        eq(t.totalSupply(), SUPPLY - 400, "supply fell");
        eq(t.balanceOf(address(b)), 600, "only the named amount");
        vm.expectRevert(Buyback.WrongState.selector);
        b.execute(PERIOD);
        refuse(PROPOSER, Buyback.PeriodUsed.selector);
        b.propose(PERIOD, 1, 1, 1, "e");
    }

    function test_proposeRefusals() public {
        _enable();
        refuse(APPROVER, Controlled.NotAllowed.selector);
        b.propose(PERIOD, 1, 1, 1, "e");
        vm.startPrank(PROPOSER);
        vm.expectRevert(Buyback.NoSurplus.selector);
        b.propose(PERIOD, 1, 0, 1, "e");
        vm.expectRevert(Buyback.NoSurplus.selector);
        b.propose(PERIOD, 1, -1, 1, "e");
        vm.expectRevert(Buyback.ZeroAmount.selector);
        b.propose(PERIOD, 0, 1, 1, "e");
        vm.expectRevert(Buyback.ZeroAmount.selector);
        b.propose(PERIOD, 1, 1, 0, "e");
        vm.expectRevert(Buyback.ZeroHash.selector);
        b.propose(PERIOD, 1, 1, 1, 0);
        vm.expectRevert(Buyback.OverSurplus.selector);
        b.propose(PERIOD, 11, 10, 1, "e");
        vm.expectRevert(Buyback.OverSpendCap.selector);
        b.propose(PERIOD, 1001, 2000, 1, "e");
        vm.expectRevert(Buyback.OverBurnCap.selector);
        b.propose(PERIOD, 1000, 2000, 501, "e");
        b.propose(PERIOD, 1000, 1000, 500, "e");
        vm.expectRevert(Buyback.PeriodUsed.selector);
        b.propose(PERIOD, 1, 1, 1, "e");
        vm.stopPrank();
    }

    function test_needsTwoDifferentApprovers() public {
        _enable();
        refuse(APPROVER, Buyback.WrongState.selector);
        b.approve(PERIOD);
        _propose(PERIOD, 400);
        refuse(PROPOSER, Controlled.NotAllowed.selector);
        b.approve(PERIOD);
        refuse(OWNER, Controlled.NotAllowed.selector);
        b.approve(PERIOD);
        vm.prank(APPROVER);
        b.approve(PERIOD);
        refuse(APPROVER, Buyback.AlreadyApproved.selector);
        b.approve(PERIOD);
        vm.warp(START + DELAY);
        vm.expectRevert(Buyback.WrongState.selector);
        b.execute(PERIOD);
        vm.prank(APPROVER2);
        b.approve(PERIOD);
        refuse(APPROVER, Buyback.WrongState.selector);
        b.approve(PERIOD);
        vm.expectRevert(Buyback.TooEarly.selector);
        b.execute(PERIOD);
    }

    function test_approvalRunsOut() public {
        _enable();
        _ready(PERIOD, 400);
        vm.warp(START + DELAY + 30 days + 1);
        vm.expectRevert(Buyback.TooLate.selector);
        b.execute(PERIOD);
        vm.warp(START + DELAY + 30 days);
        b.execute(PERIOD);
    }

    function test_roleChangeVoidsOldProposals() public {
        _enable();
        _ready(1, 1);
        _propose(2, 1);
        vm.expectEmit(address(b));
        emit Buyback.RolesSet(STRANGER, PROPOSER, APPROVER, 2);
        vm.prank(OWNER);
        b.setRoles(STRANGER, PROPOSER, APPROVER);
        vm.expectRevert(Buyback.RolesChanged.selector);
        b.execute(1);
        refuse(PROPOSER, Buyback.RolesChanged.selector);
        b.approve(2);
    }

    function test_capsAreCheckedAgain() public {
        refuse(STRANGER, Controlled.NotAllowed.selector);
        b.setCaps(1, 1);
        _enable();
        _ready(PERIOD, 400);
        vm.expectEmit(address(b));
        emit Buyback.CapsSet(799, 500);
        vm.prank(OWNER);
        b.setCaps(799, 500);
        vm.expectRevert(Buyback.OverSpendCap.selector);
        b.execute(PERIOD);
        vm.prank(OWNER);
        b.setCaps(800, 399);
        vm.expectRevert(Buyback.OverBurnCap.selector);
        b.execute(PERIOD);
    }

    function test_cancel() public {
        _enable();
        refuse(PROPOSER, Buyback.WrongState.selector);
        b.cancel(1);
        _ready(1, 1);
        refuse(GUARDIAN, Controlled.NotAllowed.selector);
        b.cancel(1);
        vm.expectEmit(address(b));
        emit Buyback.ProposalCancelled(1, APPROVER2);
        vm.prank(APPROVER2);
        b.cancel(1);
        vm.expectRevert(Buyback.WrongState.selector);
        b.execute(1);
        refuse(PROPOSER, Buyback.PeriodUsed.selector);
        b.propose(1, 1, 1, 1, "e");
        address[3] memory others = [PROPOSER, APPROVER, OWNER];
        for (uint256 i; i < 3; ++i) {
            _propose(2 + i, 1);
            vm.prank(others[i]);
            b.cancel(2 + i);
        }
    }

    function test_pause() public {
        _enable();
        _ready(1, 1);
        _propose(2, 1);
        vm.prank(GUARDIAN);
        b.pause();
        refuse(PROPOSER, Controlled.IsPaused.selector);
        b.propose(3, 1, 1, 1, "e");
        refuse(APPROVER, Controlled.IsPaused.selector);
        b.approve(2);
        vm.expectRevert(Controlled.IsPaused.selector);
        b.execute(1);
        vm.prank(OWNER);
        b.unpause();
        b.execute(1);
    }

    function test_burnsOnlyWhatItHolds() public {
        _enable();
        _ready(1, 500);
        _ready(2, 500);
        _ready(3, 1);
        b.execute(1);
        b.execute(2);
        vm.expectRevert(Buyback.BalanceTooLow.selector);
        b.execute(3);
        eq(t.totalSupply(), SUPPLY - 1000, "supply");
    }

    function testFuzz_supplyFallsByTheNamedAmount(uint256 amount) public {
        amount = bound(amount, 1, 500);
        _enable();
        _ready(PERIOD, amount);
        b.execute(PERIOD);
        eq(t.totalSupply(), SUPPLY - amount, "supply");
        eq(t.balanceOf(address(b)), 1000 - amount, "balance");
    }

    function testFuzz_surplusRule(uint256 maxSpend, int256 surplus) public {
        maxSpend = bound(maxSpend, 1, 1000);
        if (surplus % 2 == 0) surplus = surplus % 1000;
        _enable();
        if (surplus <= 0) vm.expectRevert(Buyback.NoSurplus.selector);
        else if (maxSpend > uint256(surplus)) vm.expectRevert(Buyback.OverSurplus.selector);
        vm.prank(PROPOSER);
        b.propose(PERIOD, maxSpend, surplus, 1, "e");
    }
}

contract BuybackBadTokenTest is BadTokenTest, BuybackSetup {
    function setUp() public {
        vm.warp(START);
        bad = new BadToken(HOLDER, SUPPLY);
        b = this.make(address(bad), OWNER, PROPOSER, APPROVER, APPROVER2, DELAY);
        vm.prank(HOLDER);
        bad.transfer(address(b), 1000);
        _enable();
        _ready(PERIOD, 400);
    }

    function test_fakeBurnsAreRefused() public {
        bad.set(BadToken.Mode.MovesNothing);
        vm.expectRevert(Buyback.WrongBurn.selector);
        b.execute(PERIOD);
        // Tokens leave, but the supply stays.
        bad.set(BadToken.Mode.TakesFee);
        vm.expectRevert(Buyback.WrongBurn.selector);
        b.execute(PERIOD);
        // The supply is right, but one token too many leaves.
        bad.set(BadToken.Mode.TakesExtra);
        vm.expectRevert(Buyback.WrongBurn.selector);
        b.execute(PERIOD);
        bad.set(BadToken.Mode.Good);
        b.execute(PERIOD);
        eq(bad.totalSupply(), SUPPLY - 400, "supply");
    }

    function test_reentryIsStopped() public {
        bad.reenter(address(b), abi.encodeCall(b.execute, (PERIOD)));
        b.execute(PERIOD);
        stoppedReentry();
        eq(bad.totalSupply(), SUPPLY - 400, "once");
    }
}
