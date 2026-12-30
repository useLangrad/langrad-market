// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {BadToken, BadTokenTest, Test} from "./Test.sol";
import {IERC20, Moves} from "../src/Base.sol";
import {Token} from "../src/Token.sol";
import {Vault} from "../src/Vault.sol";

contract VaultTest is Test {
    Token t;
    Vault v;
    address constant BURN = 0x000000000000000000000000000000000000dEaD;

    event Burned(address indexed payer, bytes32 indexed reason, uint256 amount, uint256 payerTotal, uint256 total);

    function setUp() public {
        vm.warp(START);
        t = newToken();
        v = new Vault(t);
        give(t, BUYER, 1000);
        give(t, STRANGER, 1000);
        vm.prank(BUYER);
        t.approve(address(v), type(uint256).max);
        vm.prank(STRANGER);
        t.approve(address(v), type(uint256).max);
    }

    /// External on purpose: a refused `new` placed directly in a test ends that test early.
    function make(IERC20 token) external {
        new Vault(token);
    }

    function test_needsAToken() public {
        vm.expectRevert(Moves.NotAToken.selector);
        this.make(IERC20(STRANGER));
        eq(v.BURN(), BURN, "burn address");
        eq(address(v.token()), address(t), "token");
    }

    function test_burnSendsAllToTheBurnAddress() public {
        uint256 supply = t.totalSupply();
        vm.expectEmit(address(v));
        emit Burned(BUYER, "extra", 100, 100, 100);
        vm.prank(BUYER);
        v.burn("extra", 100, START);

        eq(t.balanceOf(BUYER), 900, "buyer");
        eq(t.balanceOf(BURN), 100, "burn address");
        eq(t.balanceOf(address(v)), 0, "the vault holds nothing");
        eq(t.totalSupply(), supply, "supply stays; the tokens only cannot move");
        eq(v.total(), 100, "total");
        eq(v.burned(BUYER), 100, "buyer's total");
        eq(v.paid(BUYER, "extra"), 100, "for the reason");
    }

    function test_paymentsAddUp() public {
        vm.startPrank(BUYER);
        v.burn("extra", 100, START);
        v.burn("extra", 50, START);
        v.burn("other", 7, START);
        vm.stopPrank();
        vm.prank(STRANGER);
        v.burn("extra", 1, START);

        eq(v.paid(BUYER, "extra"), 150, "same reason");
        eq(v.paid(BUYER, "other"), 7, "other reason");
        eq(v.burned(BUYER), 157, "buyer");
        eq(v.burned(STRANGER), 1, "stranger");
        eq(v.total(), 158, "total");
        eq(t.balanceOf(BURN), 158, "burn address");
    }

    function test_refusals() public {
        refuse(BUYER, Vault.ZeroAmount.selector);
        v.burn("extra", 0, START);
        refuse(BUYER, Vault.ZeroReason.selector);
        v.burn(bytes32(0), 1, START);
        vm.warp(START + 1);
        refuse(BUYER, Vault.Expired.selector);
        v.burn("extra", 1, START);
        eq(v.total(), 0, "nothing counted");
        eq(t.balanceOf(BURN), 0, "nothing burned");
    }

    function test_cannotBurnMoreThanHeldOrAllowed() public {
        vm.prank(BUYER);
        vm.expectRevert();
        v.burn("extra", 1001, START);
        vm.prank(BUYER);
        t.approve(address(v), 5);
        vm.prank(BUYER);
        vm.expectRevert();
        v.burn("extra", 6, START);
        eq(v.total(), 0, "nothing counted");
    }

    function test_nothingCanLeaveTheBurnAddressThroughTheVault() public {
        vm.prank(BUYER);
        v.burn("extra", 100, START);
        // Tokens sent to the vault by mistake stay there: it has no way to send anything.
        give(t, address(v), 5);
        eq(t.balanceOf(address(v)), 5, "stuck");
        eq(v.total(), 100, "not counted");
    }

    function testFuzz_countsMatchTheBurnAddress(uint256 a, uint256 b, bytes32 reason) public {
        vm.assume(reason != bytes32(0));
        a = bound(a, 1, 1000);
        b = bound(b, 1, 1000);
        vm.prank(BUYER);
        v.burn(reason, a, START);
        vm.prank(STRANGER);
        v.burn(reason, b, START);
        eq(t.balanceOf(BURN), a + b, "burn address");
        eq(v.total(), a + b, "total");
        eq(v.burned(BUYER) + v.burned(STRANGER), v.total(), "sum of payers");
    }
}

contract VaultBadTokenTest is BadTokenTest {
    Vault v;
    address constant BURN = 0x000000000000000000000000000000000000dEaD;

    function setUp() public {
        vm.warp(START);
        bad = new BadToken(BUYER, 1000);
        v = new Vault(IERC20(address(bad)));
        vm.prank(BUYER);
        bad.approve(address(v), 1000);
    }

    function test_returnsNothingWorks() public {
        bad.set(BadToken.Mode.ReturnsNothing);
        vm.prank(BUYER);
        v.burn("a", 100, START);
        eq(bad.balanceOf(BURN), 100, "burned");
    }

    function test_badTokensAreRefused() public {
        bad.set(BadToken.Mode.ReturnsFalse);
        refuse(BUYER, Moves.TransferFailed.selector);
        v.burn("a", 100, START);
        bad.set(BadToken.Mode.ReturnsShort);
        refuse(BUYER, Moves.TransferFailed.selector);
        v.burn("a", 100, START);
        bad.set(BadToken.Mode.RevertsEmpty);
        refuse(BUYER, Moves.TransferFailed.selector);
        v.burn("a", 100, START);
        bad.set(BadToken.Mode.MovesNothing);
        refuseAmount(BUYER, 100, 0);
        v.burn("a", 100, START);
        bad.set(BadToken.Mode.TakesFee);
        refuseAmount(BUYER, 100, 99);
        v.burn("a", 100, START);
        bad.set(BadToken.Mode.TakesExtra);
        refuseAmount(BUYER, 100, 101);
        v.burn("a", 100, START);
        eq(v.total(), 0, "no record");
        eq(v.paid(BUYER, "a"), 0, "no record for the reason");
    }

    function test_reentryIsStopped() public {
        bad.reenter(address(v), abi.encodeCall(v.burn, ("b", 1, START)));
        vm.prank(BUYER);
        v.burn("a", 100, START);
        stoppedReentry();
        eq(bad.balanceOf(BURN), 100, "burned once");
        eq(v.total(), 100, "counted once");
    }
}
