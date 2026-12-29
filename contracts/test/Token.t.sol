// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {Test} from "./Test.sol";
import {Token} from "../src/Token.sol";

contract TokenTest is Test {
    Token t;

    function setUp() public {
        t = newToken();
    }

    function test_startsAsConfigured() public view {
        eq(keccak256(bytes(t.name())), keccak256("Test"), "name");
        eq(keccak256(bytes(t.symbol())), keccak256("TST"), "symbol");
        eq(t.decimals(), 18, "decimals");
        eq(t.totalSupply(), SUPPLY, "supply");
        eq(t.balanceOf(HOLDER), SUPPLY, "holder");
    }

    /// External on purpose: a refused `new` placed directly in a test ends that test early.
    function make(uint256 supply, address holder) external {
        new Token("a", "b", supply, holder);
    }

    function test_constructorRefusals() public {
        vm.expectRevert(Token.ZeroAddress.selector);
        this.make(1, address(0));
        vm.expectRevert(Token.ZeroSupply.selector);
        this.make(0, HOLDER);
    }

    function test_constructorEvent() public {
        vm.expectEmit();
        emit Token.Transfer(address(0), HOLDER, 5);
        new Token("a", "b", 5, HOLDER);
    }

    function test_transfer() public {
        vm.expectEmit(address(t));
        emit Token.Transfer(HOLDER, BUYER, 5);
        vm.prank(HOLDER);
        yes(t.transfer(BUYER, 5), "returns true");
        eq(t.balanceOf(BUYER), 5, "to");
        eq(t.balanceOf(HOLDER), SUPPLY - 5, "from");
    }

    function test_transferToSelfChangesNothing() public {
        vm.prank(HOLDER);
        t.transfer(HOLDER, 5);
        eq(t.balanceOf(HOLDER), SUPPLY, "balance");
    }

    function test_transferRefusals() public {
        refuse(BUYER, Token.BalanceTooLow.selector);
        t.transfer(SELLER, 1);
        refuse(HOLDER, Token.ZeroAddress.selector);
        t.transfer(address(0), 1);
    }

    function test_approveAndTransferFrom() public {
        vm.expectEmit(address(t));
        emit Token.Approval(HOLDER, BUYER, 10);
        vm.prank(HOLDER);
        yes(t.approve(BUYER, 10), "returns true");
        vm.prank(BUYER);
        yes(t.transferFrom(HOLDER, SELLER, 4), "returns true");
        eq(t.allowance(HOLDER, BUYER), 6, "allowance");
        eq(t.balanceOf(SELLER), 4, "moved");
        refuse(BUYER, Token.AllowanceTooLow.selector);
        t.transferFrom(HOLDER, SELLER, 7);
        refuse(HOLDER, Token.ZeroAddress.selector);
        t.approve(address(0), 1);
    }

    function test_unlimitedAllowanceStays() public {
        vm.prank(HOLDER);
        t.approve(BUYER, type(uint256).max);
        vm.prank(BUYER);
        t.transferFrom(HOLDER, SELLER, 4);
        eq(t.allowance(HOLDER, BUYER), type(uint256).max, "allowance");
    }

    function test_burn() public {
        vm.expectEmit(address(t));
        emit Token.Transfer(HOLDER, address(0), 7);
        vm.prank(HOLDER);
        t.burn(7);
        eq(t.totalSupply(), SUPPLY - 7, "supply");
        eq(t.balanceOf(HOLDER), SUPPLY - 7, "balance");
        refuse(BUYER, Token.BalanceTooLow.selector);
        t.burn(1);
    }

    function testFuzz_transferKeepsSum(uint256 amount, address to) public {
        vm.assume(to != address(0) && to != HOLDER);
        amount = bound(amount, 0, SUPPLY);
        give(t, to, amount);
        eq(t.balanceOf(HOLDER) + t.balanceOf(to), SUPPLY, "sum");
        eq(t.balanceOf(to), amount, "to");
    }

    function testFuzz_transferFromNeverExceedsAllowance(uint256 allowed, uint256 amount) public {
        allowed = bound(allowed, 0, SUPPLY);
        amount = bound(amount, 0, SUPPLY);
        vm.prank(HOLDER);
        t.approve(BUYER, allowed);
        if (amount > allowed) vm.expectRevert(Token.AllowanceTooLow.selector);
        vm.prank(BUYER);
        t.transferFrom(HOLDER, BUYER, amount);
        eq(t.balanceOf(BUYER), amount > allowed ? 0 : amount, "moved");
    }
}

contract TokenHandler is Test {
    Token public t;
    uint256 public burned;
    address[3] people = [HOLDER, BUYER, SELLER];

    constructor() {
        t = newToken();
    }

    function transfer(uint256 from, uint256 to, uint256 amount) external {
        address sender = people[from % 3];
        amount = bound(amount, 0, t.balanceOf(sender));
        vm.prank(sender);
        t.transfer(people[to % 3], amount);
    }

    function transferFrom(uint256 from, uint256 by, uint256 to, uint256 amount) external {
        address sender = people[from % 3];
        address spender = people[by % 3];
        amount = bound(amount, 0, t.balanceOf(sender));
        vm.prank(sender);
        t.approve(spender, amount);
        vm.prank(spender);
        t.transferFrom(sender, people[to % 3], amount);
    }

    function burn(uint256 from, uint256 amount) external {
        address sender = people[from % 3];
        amount = bound(amount, 0, t.balanceOf(sender));
        vm.prank(sender);
        t.burn(amount);
        burned += amount;
    }

    function sum() external view returns (uint256) {
        return t.balanceOf(HOLDER) + t.balanceOf(BUYER) + t.balanceOf(SELLER);
    }
}

contract TokenInvariants is Test {
    TokenHandler h;

    function setUp() public {
        h = new TokenHandler();
    }

    function targetContracts() public view returns (address[] memory list) {
        list = new address[](1);
        list[0] = address(h);
    }

    function invariant_supplyOnlyFallsByBurns() public view {
        eq(h.t().totalSupply(), SUPPLY - h.burned(), "supply");
    }

    function invariant_balancesAddUpToSupply() public view {
        eq(h.sum(), h.t().totalSupply(), "sum");
    }
}
