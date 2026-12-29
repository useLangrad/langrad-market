// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {BadToken, BadTokenTest, Test} from "./Test.sol";
import {IERC20, Moves} from "../src/Base.sol";
import {Token} from "../src/Token.sol";
import {Checkout} from "../src/Checkout.sol";

contract CheckoutTest is Test {
    Token t;
    Checkout c;
    bytes32 constant ORDER = "order";

    function setUp() public {
        vm.warp(START);
        t = newToken();
        c = new Checkout(t, TREASURY);
        give(t, BUYER, 1000);
        give(t, STRANGER, 1000);
        vm.prank(BUYER);
        t.approve(address(c), type(uint256).max);
        vm.prank(STRANGER);
        t.approve(address(c), type(uint256).max);
    }

    /// External on purpose: a refused `new` placed directly in a test ends that test early.
    function make(IERC20 token, address treasury) external {
        new Checkout(token, treasury);
    }

    function test_constructorRefusals() public {
        vm.expectRevert(Moves.NotAToken.selector);
        this.make(IERC20(STRANGER), TREASURY);
        vm.expectRevert(Checkout.BadTreasury.selector);
        this.make(t, address(0));
        vm.expectRevert(Checkout.BadTreasury.selector);
        this.make(t, address(t));
    }

    function test_pay() public {
        vm.expectEmit(address(c));
        emit Checkout.Paid(ORDER, BUYER, 100, START);
        vm.prank(BUYER);
        c.pay(ORDER, 100, START);
        eq(t.balanceOf(TREASURY), 100, "treasury");
        eq(t.balanceOf(BUYER), 900, "payer");
        eq(t.balanceOf(address(c)), 0, "holds nothing");
        yes(c.paid(BUYER, ORDER), "recorded");
    }

    function test_refusals() public {
        refuse(BUYER, Checkout.ZeroAmount.selector);
        c.pay(ORDER, 0, START);
        refuse(BUYER, Checkout.Expired.selector);
        c.pay(ORDER, 1, START - 1);
        refuse(BUYER, Token.BalanceTooLow.selector);
        c.pay(ORDER, 1001, START);
        yes(!c.paid(BUYER, ORDER), "a failed payment leaves no record");
        vm.prank(BUYER);
        c.pay(ORDER, 1, START);
        refuse(BUYER, Checkout.AlreadyPaid.selector);
        c.pay(ORDER, 1, START);
    }

    function test_strangerCannotUseUpAnOrder() public {
        vm.prank(STRANGER);
        c.pay(ORDER, 1, START);
        vm.prank(BUYER);
        c.pay(ORDER, 100, START);
        eq(t.balanceOf(TREASURY), 101, "both arrived");
    }

    function test_treasuryCannotPayItself() public {
        give(t, TREASURY, 10);
        vm.prank(TREASURY);
        t.approve(address(c), 10);
        refuseAmount(TREASURY, 10, 0);
        c.pay(ORDER, 10, START);
    }

    function testFuzz_payMovesExactlyTheAmount(bytes32 order, uint256 amount, uint256 expiry, uint256 at) public {
        amount = bound(amount, 1, 1000);
        at = bound(at, START, START + 1000 days);
        expiry = bound(expiry, START, START + 1000 days);
        vm.warp(at);
        bool late = at > expiry;
        if (late) vm.expectRevert(Checkout.Expired.selector);
        vm.prank(BUYER);
        c.pay(order, amount, expiry);
        eq(t.balanceOf(TREASURY), late ? 0 : amount, "treasury");
        eq(t.balanceOf(BUYER), late ? 1000 : 1000 - amount, "payer");
    }
}

contract CheckoutBadTokenTest is BadTokenTest {
    Checkout c;

    function setUp() public {
        vm.warp(START);
        bad = new BadToken(BUYER, 1000);
        c = new Checkout(IERC20(address(bad)), TREASURY);
        vm.prank(BUYER);
        bad.approve(address(c), 1000);
    }

    function test_returnsNothingWorks() public {
        bad.set(BadToken.Mode.ReturnsNothing);
        vm.prank(BUYER);
        c.pay("a", 100, START);
        eq(bad.balanceOf(TREASURY), 100, "treasury");
    }

    function test_badTokensAreRefused() public {
        bad.set(BadToken.Mode.ReturnsFalse);
        refuse(BUYER, Moves.TransferFailed.selector);
        c.pay("a", 100, START);
        bad.set(BadToken.Mode.ReturnsShort);
        refuse(BUYER, Moves.TransferFailed.selector);
        c.pay("a", 100, START);
        bad.set(BadToken.Mode.RevertsEmpty);
        refuse(BUYER, Moves.TransferFailed.selector);
        c.pay("a", 100, START);
        bad.set(BadToken.Mode.MovesNothing);
        refuseAmount(BUYER, 100, 0);
        c.pay("a", 100, START);
        bad.set(BadToken.Mode.TakesFee);
        refuseAmount(BUYER, 100, 99);
        c.pay("a", 100, START);
        bad.set(BadToken.Mode.TakesExtra);
        refuseAmount(BUYER, 100, 101);
        c.pay("a", 100, START);
        yes(!c.paid(BUYER, "a"), "no record");
    }

    function test_reentryIsStopped() public {
        bad.reenter(address(c), abi.encodeCall(c.pay, ("b", 1, START)));
        vm.prank(BUYER);
        c.pay("a", 100, START);
        stoppedReentry();
        eq(bad.balanceOf(TREASURY), 100, "paid once");
    }
}
