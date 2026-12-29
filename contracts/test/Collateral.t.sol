// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {BadToken, BadTokenTest, Test} from "./Test.sol";
import {IERC20, Moves} from "../src/Base.sol";
import {Token} from "../src/Token.sol";
import {Collateral} from "../src/Collateral.sol";

contract CollateralTest is Test {
    Token t;
    Collateral c;
    bytes32 id;
    bytes32 constant ORDER = "order";
    uint256 constant ENDS = START + 10 days;
    uint256 constant APPEAL = 3 days;
    uint256 constant DECIDE = 30 days;
    uint256 constant COOLDOWN = 7 days;
    Collateral.Role constant R = Collateral.Role.Provider;

    // SELLER is the depositor and BUYER the client in these tests.
    function setUp() public {
        vm.warp(START);
        t = newToken();
        c = this.make(t, ARBITER, APPEAL, DECIDE, COOLDOWN);
        give(t, SELLER, 1000);
        vm.startPrank(SELLER);
        t.approve(address(c), type(uint256).max);
        c.deposit(R, 1000);
        vm.stopPrank();
        id = c.jobId(SELLER, ORDER);
    }

    /// External on purpose: a refused `new` placed directly in a test ends that test early.
    function make(IERC20 token, address arbiter, uint256 a, uint256 b, uint256 d) external returns (Collateral) {
        return new Collateral(token, arbiter, a, b, d, [uint256(600), 500, 0]);
    }

    function _lock() internal {
        vm.prank(SELLER);
        c.lock(R, ORDER, BUYER, 400, ENDS);
    }

    function _claim() internal {
        _lock();
        vm.prank(BUYER);
        c.claim(id, "evidence");
    }

    function _account(uint256 free, uint256 locked, uint256 cooling) internal view {
        (uint256 f, uint256 l, uint256 k,) = c.accounts(SELLER, R);
        eq(f, free, "free");
        eq(l, locked, "locked");
        eq(k, cooling, "cooling");
    }

    function _closedForGood() internal {
        bytes4 err = Collateral.WrongState.selector;
        for (uint256 i; i < 2; ++i) {
            refuse(BUYER, err);
            c.release(id);
            refuse(BUYER, err);
            c.claim(id, "x");
            refuse(SELLER, err);
            c.appeal(id, "x");
            refuse(ARBITER, err);
            c.decide(id, 1, "x");
            vm.expectRevert(err);
            c.settleSilent(id);
            vm.warp(block.timestamp + 300 days);
        }
    }

    function _expectClosed(Collateral.Outcome outcome, uint256 toClient, uint256 back) internal {
        vm.expectEmit(address(c));
        emit Collateral.JobClosed(id, outcome, toClient, back);
    }

    function test_constructorRefusals() public {
        vm.expectRevert(Moves.NotAToken.selector);
        this.make(IERC20(STRANGER), ARBITER, 1, 1, 1);
        vm.expectRevert(Collateral.ZeroAddress.selector);
        this.make(t, address(0), 1, 1, 1);
        uint256 long = 180 days + 1;
        uint256[3][6] memory w = [
            [uint256(0), 1, 1],
            [uint256(1), 0, 1],
            [uint256(1), 1, 0],
            [long, 1, 1],
            [uint256(1), long, 1],
            [uint256(1), 1, long]
        ];
        for (uint256 i; i < 6; ++i) {
            vm.expectRevert(Collateral.BadWindow.selector);
            this.make(t, ARBITER, w[i][0], w[i][1], w[i][2]);
        }
    }

    function test_deposit() public {
        give(t, SELLER, 50);
        vm.expectEmit(address(c));
        emit Collateral.Deposited(SELLER, Collateral.Role.Seller, 50);
        vm.prank(SELLER);
        c.deposit(Collateral.Role.Seller, 50);
        (uint256 free,,,) = c.accounts(SELLER, Collateral.Role.Seller);
        eq(free, 50, "roles are kept apart");
        _account(1000, 0, 0);
        refuse(SELLER, Collateral.ZeroAmount.selector);
        c.deposit(R, 0);
        refuse(SELLER, Token.BalanceTooLow.selector);
        c.deposit(R, 1);
    }

    function test_withdrawalWaitsForTheCooldown() public {
        refuse(SELLER, Collateral.ZeroAmount.selector);
        c.requestWithdrawal(R, 0);
        refuse(SELLER, Collateral.OverFree.selector);
        c.requestWithdrawal(R, 1001);
        refuse(SELLER, Collateral.ZeroAmount.selector);
        c.withdraw(R);
        vm.expectEmit(address(c));
        emit Collateral.WithdrawalRequested(SELLER, R, 300, START + COOLDOWN);
        vm.prank(SELLER);
        c.requestWithdrawal(R, 300);
        _account(700, 0, 300);
        vm.warp(START + 1 days);
        vm.prank(SELLER);
        c.requestWithdrawal(R, 100);
        vm.warp(START + 1 days + COOLDOWN - 1);
        refuse(SELLER, Collateral.TooEarly.selector);
        c.withdraw(R);
        vm.warp(START + 1 days + COOLDOWN);
        vm.expectEmit(address(c));
        emit Collateral.Withdrawn(SELLER, R, 400);
        vm.prank(SELLER);
        c.withdraw(R);
        eq(t.balanceOf(SELLER), 400, "paid");
        _account(600, 0, 0);
        refuse(SELLER, Collateral.ZeroAmount.selector);
        c.withdraw(R);
    }

    function test_cancelWithdrawal() public {
        refuse(SELLER, Collateral.ZeroAmount.selector);
        c.cancelWithdrawal(R);
        vm.prank(SELLER);
        c.requestWithdrawal(R, 300);
        vm.expectEmit(address(c));
        emit Collateral.WithdrawalCancelled(SELLER, R, 300);
        vm.prank(SELLER);
        c.cancelWithdrawal(R);
        _account(1000, 0, 0);
    }

    function test_lock() public {
        vm.expectEmit(address(c));
        emit Collateral.JobLocked(id, SELLER, BUYER, R, ORDER, 400, ENDS);
        _lock();
        _account(600, 400, 0);
        refuse(SELLER, Collateral.OverFree.selector);
        c.requestWithdrawal(R, 601);
    }

    function test_lockRefusals() public {
        vm.startPrank(SELLER);
        vm.expectRevert(Collateral.ZeroAddress.selector);
        c.lock(R, ORDER, address(0), 1, ENDS);
        vm.expectRevert(Collateral.BadParty.selector);
        c.lock(R, ORDER, SELLER, 1, ENDS);
        vm.expectRevert(Collateral.BadParty.selector);
        c.lock(R, ORDER, address(c), 1, ENDS);
        vm.expectRevert(Collateral.BadParty.selector);
        c.lock(R, ORDER, ARBITER, 1, ENDS);
        vm.expectRevert(Collateral.ZeroAmount.selector);
        c.lock(R, ORDER, BUYER, 0, ENDS);
        vm.expectRevert(Collateral.OverRoleCap.selector);
        c.lock(R, ORDER, BUYER, 601, ENDS);
        vm.expectRevert(Collateral.OverRoleCap.selector);
        c.lock(Collateral.Role.Evaluator, ORDER, BUYER, 1, ENDS);
        vm.expectRevert(Collateral.BadEnd.selector);
        c.lock(R, ORDER, BUYER, 1, START);
        vm.expectRevert(Collateral.BadEnd.selector);
        c.lock(R, ORDER, BUYER, 1, START + 365 days + 1);
        vm.expectRevert(Collateral.OverFree.selector);
        c.lock(Collateral.Role.Seller, ORDER, BUYER, 1, ENDS);
        c.lock(R, ORDER, BUYER, 600, ENDS);
        vm.expectRevert(Collateral.JobExists.selector);
        c.lock(R, ORDER, BUYER, 1, ENDS);
        vm.expectRevert(Collateral.OverFree.selector);
        c.lock(R, "other", BUYER, 401, ENDS);
        vm.stopPrank();
        refuse(ARBITER, Collateral.BadParty.selector);
        c.lock(R, ORDER, BUYER, 1, ENDS);
    }

    function test_releaseByClient() public {
        vm.expectRevert(Collateral.WrongState.selector);
        c.release(id);
        _lock();
        refuse(SELLER, Collateral.TooEarly.selector);
        c.release(id);
        _expectClosed(Collateral.Outcome.ReleasedByClient, 0, 400);
        vm.prank(BUYER);
        c.release(id);
        _account(1000, 0, 0);
        _closedForGood();
    }

    function test_releaseAfterTheClaimTime() public {
        _lock();
        vm.warp(ENDS);
        refuse(SELLER, Collateral.TooEarly.selector);
        c.release(id);
        vm.warp(ENDS + 1);
        refuse(BUYER, Collateral.TooLate.selector);
        c.claim(id, "evidence");
        _expectClosed(Collateral.Outcome.ClaimTimeOver, 0, 400);
        vm.prank(STRANGER);
        c.release(id);
        _account(1000, 0, 0);
    }

    function test_claimFreezesOnlyThatJob() public {
        _lock();
        bytes32 other = c.jobId(SELLER, "other");
        vm.prank(SELLER);
        c.lock(R, "other", STRANGER, 100, ENDS);
        refuse(SELLER, Collateral.NotAllowed.selector);
        c.claim(id, "evidence");
        refuse(STRANGER, Collateral.NotAllowed.selector);
        c.claim(id, "evidence");
        refuse(BUYER, Collateral.ZeroHash.selector);
        c.claim(id, 0);
        vm.warp(ENDS);
        vm.expectEmit(address(c));
        emit Collateral.ClaimOpened(id, "evidence", ENDS + APPEAL, ENDS + APPEAL + DECIDE);
        vm.prank(BUYER);
        c.claim(id, "evidence");
        refuse(BUYER, Collateral.WrongState.selector);
        c.claim(id, "again");
        vm.warp(ENDS + 1);
        refuse(SELLER, Collateral.WrongState.selector);
        c.release(id);
        c.release(other);
        vm.prank(SELLER);
        c.requestWithdrawal(R, 600);
        _account(0, 400, 600);
    }

    function test_clientCanDropAClaim() public {
        _claim();
        vm.prank(BUYER);
        c.release(id);
        _account(1000, 0, 0);
        _closedForGood();
    }

    function test_appeal() public {
        _lock();
        refuse(SELLER, Collateral.WrongState.selector);
        c.appeal(id, "answer");
        vm.prank(BUYER);
        c.claim(id, "evidence");
        refuse(BUYER, Collateral.NotAllowed.selector);
        c.appeal(id, "answer");
        refuse(SELLER, Collateral.ZeroHash.selector);
        c.appeal(id, 0);
        vm.warp(START + APPEAL + 1);
        refuse(SELLER, Collateral.TooLate.selector);
        c.appeal(id, "answer");
        vm.warp(START + APPEAL);
        vm.expectEmit(address(c));
        emit Collateral.ClaimAppealed(id, "answer");
        vm.prank(SELLER);
        c.appeal(id, "answer");
        refuse(SELLER, Collateral.AlreadyAppealed.selector);
        c.appeal(id, "answer");
    }

    function test_decideWaitsForTheAppealWindow() public {
        _claim();
        vm.warp(START + APPEAL);
        refuse(ARBITER, Collateral.TooEarly.selector);
        c.decide(id, 100, "reason");
        vm.warp(START + APPEAL + 1);
        vm.prank(ARBITER);
        c.decide(id, 100, "reason");
        _account(900, 0, 0);
    }

    function test_decideAfterAppeal() public {
        _lock();
        refuse(ARBITER, Collateral.WrongState.selector);
        c.decide(id, 100, "reason");
        vm.prank(BUYER);
        c.claim(id, "evidence");
        vm.prank(SELLER);
        c.appeal(id, "answer");
        refuse(BUYER, Collateral.NotAllowed.selector);
        c.decide(id, 400, "reason");
        refuse(SELLER, Collateral.NotAllowed.selector);
        c.decide(id, 0, "reason");
        refuse(ARBITER, Collateral.OverExposure.selector);
        c.decide(id, 401, "reason");
        refuse(ARBITER, Collateral.ZeroHash.selector);
        c.decide(id, 400, 0);
        vm.expectEmit(address(c));
        emit Collateral.ClaimDecided(id, "reason");
        _expectClosed(Collateral.Outcome.Decided, 400, 0);
        vm.prank(ARBITER);
        c.decide(id, 400, "reason");
        _account(600, 0, 0);
        _closedForGood();
        vm.expectEmit(address(c));
        emit Collateral.Collected(BUYER, 400);
        vm.prank(STRANGER);
        c.collect(BUYER);
        eq(t.balanceOf(BUYER), 400, "award");
        vm.expectRevert(Collateral.NothingOwed.selector);
        c.collect(BUYER);
    }

    function test_silentArbiterMeansNoPenalty() public {
        _claim();
        vm.warp(START + APPEAL + DECIDE);
        vm.expectRevert(Collateral.TooEarly.selector);
        c.settleSilent(id);
        vm.warp(START + APPEAL + DECIDE + 1);
        refuse(ARBITER, Collateral.TooLate.selector);
        c.decide(id, 1, "reason");
        _expectClosed(Collateral.Outcome.ArbiterSilent, 0, 400);
        vm.prank(STRANGER);
        c.settleSilent(id);
        _account(1000, 0, 0);
        _closedForGood();
    }

    function testFuzz_lossNeverExceedsTheExposure(uint256 exposure, uint256 award, uint256 cooling) public {
        exposure = bound(exposure, 1, 600);
        award = bound(award, 0, 800);
        cooling = bound(cooling, 1, 1000 - exposure);
        vm.prank(SELLER);
        c.lock(R, ORDER, BUYER, exposure, ENDS);
        vm.prank(SELLER);
        c.requestWithdrawal(R, cooling);
        vm.prank(BUYER);
        c.claim(id, "e");
        vm.prank(SELLER);
        c.appeal(id, "a");
        bool over = award > exposure;
        if (over) vm.expectRevert(Collateral.OverExposure.selector);
        vm.prank(ARBITER);
        c.decide(id, award, "w");
        if (over) _account(1000 - exposure - cooling, exposure, cooling);
        else _account(1000 - cooling - award, 0, cooling);
        eq(c.owed(BUYER), over ? 0 : award, "award");
    }
}

contract CollateralBadTokenTest is BadTokenTest {
    Collateral c;
    Collateral.Role constant R = Collateral.Role.Provider;

    function setUp() public {
        vm.warp(START);
        bad = new BadToken(SELLER, 1000);
        c = new Collateral(IERC20(address(bad)), ARBITER, 1, 1, 1, [uint256(1000), 0, 0]);
        vm.prank(SELLER);
        bad.approve(address(c), 1000);
    }

    function test_returnsNothingWorks() public {
        bad.set(BadToken.Mode.ReturnsNothing);
        vm.startPrank(SELLER);
        c.deposit(R, 100);
        c.requestWithdrawal(R, 100);
        vm.warp(START + 1);
        c.withdraw(R);
        vm.stopPrank();
        eq(bad.balanceOf(SELLER), 1000, "back");
    }

    function test_badTokensAreRefused() public {
        bad.set(BadToken.Mode.ReturnsFalse);
        refuse(SELLER, Moves.TransferFailed.selector);
        c.deposit(R, 100);
        bad.set(BadToken.Mode.TakesFee);
        refuseAmount(SELLER, 100, 99);
        c.deposit(R, 100);
        (uint256 free,,,) = c.accounts(SELLER, R);
        eq(free, 0, "nothing credited");
    }

    function test_reentryIsStopped() public {
        bad.reenter(address(c), abi.encodeCall(c.deposit, (R, 1)));
        vm.prank(SELLER);
        c.deposit(R, 200);
        stoppedReentry();

        vm.startPrank(SELLER);
        bytes32 id = c.lock(R, "a", BUYER, 100, START + 9);
        c.requestWithdrawal(R, 100);
        vm.warp(START + 1);
        bad.reenter(address(c), abi.encodeCall(c.withdraw, (R)));
        c.withdraw(R);
        vm.stopPrank();
        stoppedReentry();

        vm.prank(BUYER);
        c.claim(id, "e");
        vm.prank(SELLER);
        c.appeal(id, "a");
        vm.prank(ARBITER);
        c.decide(id, 100, "w");
        bad.reenter(address(c), abi.encodeCall(c.collect, (BUYER)));
        c.collect(BUYER);
        stoppedReentry();
        eq(bad.balanceOf(BUYER), 100, "once");
    }
}

contract CollateralHandler is Test {
    Token public t;
    Collateral public c;
    bytes32[] public ids;
    uint256[11] public hits;
    bool public overExposure;
    bool public touchedElsewhere;
    address[4] people = [address(0xE1), address(0xE2), address(0xE3), address(0xE4)];
    uint256 now_ = START;

    constructor() {
        vm.warp(START);
        t = newToken();
        c = new Collateral(t, ARBITER, 2 days, 2 days, 1 days, [uint256(5 ether), 7 ether, 9 ether]);
        for (uint256 i; i < 4; ++i) {
            give(t, people[i], 1000 ether);
            vm.prank(people[i]);
            t.approve(address(c), type(uint256).max);
        }
    }

    function count() external view returns (uint256) {
        return ids.length;
    }

    function totalOwed() public view returns (uint256 sum) {
        for (uint256 i; i < 4; ++i) {
            sum += c.owed(people[i]);
        }
    }

    function totals() public view returns (uint256 unlocked, uint256 locked) {
        for (uint256 i; i < 4; ++i) {
            for (uint8 r; r < 3; ++r) {
                (uint256 f, uint256 l, uint256 k,) = c.accounts(people[i], Collateral.Role(r));
                unlocked += f + k;
                locked += l;
            }
        }
    }

    /// Mostly the right caller, sometimes a wrong one. Refused calls are fine.
    function step(uint256 op, uint256 pick, uint256 value, uint256 seconds_) external {
        op = op % 11;
        now_ += bound(seconds_, 0, 4 hours);
        vm.warp(now_);
        if (op <= 5) _onAccount(op, pick, value);
        else if (ids.length != 0) _onJob(op, pick, value);
    }

    function _onAccount(uint256 op, uint256 pick, uint256 value) private {
        address someone = people[pick % 4];
        Collateral.Role role = Collateral.Role(uint8((pick >> 16) % 3));
        bytes memory data;
        if (op == 0) data = abi.encodeCall(c.deposit, (role, bound(value, 1, 10 ether)));
        if (op == 1) data = abi.encodeCall(c.requestWithdrawal, (role, bound(value, 1, 10 ether)));
        if (op == 2) data = abi.encodeCall(c.cancelWithdrawal, (role));
        if (op == 3) data = abi.encodeCall(c.withdraw, (role));
        if (op == 4) data = abi.encodeCall(c.collect, (someone));
        if (op == 5) data = _lockData(role, pick, value);
        vm.prank(someone);
        (bool ok, bytes memory ret) = address(c).call(data);
        if (!ok) return;
        ++hits[op];
        if (op == 5) ids.push(abi.decode(ret, (bytes32)));
    }

    function _lockData(Collateral.Role role, uint256 pick, uint256 value) private view returns (bytes memory) {
        address client = people[(pick >> 8) % 4];
        uint256 ends = now_ + 1 + value % 4 days;
        return abi.encodeCall(c.lock, (role, bytes32(pick % 4096), client, bound(value, 1, 9 ether), ends));
    }

    function _onJob(uint256 op, uint256 pick, uint256 value) private {
        // Early endings are made rarer, so that jobs get as far as a decision.
        if (op == 6 && value % 5 != 0) return;
        bytes32 id = _pick(pick);
        (address depositor, address client,,,, uint256 exposure,,,) = c.jobs(id);
        address by = people[pick % 4];
        bytes memory data;
        if (op == 6) data = abi.encodeCall(c.release, (id));
        if (op == 7) data = abi.encodeCall(c.claim, (id, "e"));
        if (op == 8) data = abi.encodeCall(c.appeal, (id, "a"));
        if (op == 9) data = abi.encodeCall(c.decide, (id, value % (exposure + 2), "w"));
        if (op == 10) data = abi.encodeCall(c.settleSilent, (id));
        if (value % 7 != 0) {
            if (op == 7) by = client;
            if (op == 8) by = depositor;
            if (op == 9) by = ARBITER;
        }
        _act(op, by, exposure, data);
    }

    /// Mostly a recent live job, sometimes any job.
    function _pick(uint256 pick) private view returns (bytes32 id) {
        uint256 n = ids.length;
        if (pick % 5 == 0) return ids[(pick >> 8) % n];
        uint256 start = (pick >> 8) % 4;
        for (uint256 i = start; i < start + 8; ++i) {
            id = ids[n - 1 - i % n];
            (,,, Collateral.State s,,,,,) = c.jobs(id);
            if (s != Collateral.State.Closed) return id;
        }
    }

    function _act(uint256 op, address by, uint256 exposure, bytes memory data) private {
        (uint256 unlockedBefore, uint256 lockedBefore) = totals();
        uint256 owedBefore = totalOwed();
        vm.prank(by);
        (bool ok,) = address(c).call(data);
        if (!ok) return;
        ++hits[op];
        (uint256 unlocked, uint256 locked) = totals();
        if (totalOwed() - owedBefore > exposure) overExposure = true;
        if (unlocked < unlockedBefore || lockedBefore - locked > exposure) touchedElsewhere = true;
    }
}

contract CollateralInvariants is Test {
    CollateralHandler h;

    function setUp() public {
        h = new CollateralHandler();
    }

    function targetContracts() public view returns (address[] memory list) {
        list = new address[](1);
        list[0] = address(h);
    }

    function _check() internal view {
        Collateral c = h.c();
        uint256 live;
        for (uint256 i; i < h.count(); ++i) {
            (,,, Collateral.State s,, uint256 exposure,,,) = c.jobs(h.ids(i));
            if (s != Collateral.State.Closed) live += exposure;
        }
        (uint256 unlocked, uint256 locked) = h.totals();
        eq(locked, live, "locked is the sum of live jobs");
        eq(h.t().balanceOf(address(c)), unlocked + locked + h.totalOwed(), "balance is what is owed");
        yes(!h.overExposure(), "award above exposure");
        yes(!h.touchedElsewhere(), "money outside the job touched");
    }

    function invariant_balanceIsWhatIsOwed() public view {
        _check();
    }

    function test_handlerReachesEveryCall() public {
        for (uint256 i; i < 3000; ++i) {
            uint256 r = uint256(keccak256(abi.encode(i)));
            h.step(r, r >> 64, r >> 128, r >> 192);
        }
        for (uint256 op; op < 11; ++op) {
            yes(h.hits(op) > 2, "every call succeeded a few times");
        }
        _check();
    }
}
