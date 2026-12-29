// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {Test} from "./Test.sol";
import {Registry} from "../src/Registry.sol";

contract RegistryTest is Test {
    Registry r;

    function setUp() public {
        r = new Registry();
    }

    function _register() internal returns (uint256) {
        vm.prank(BUYER);
        return r.register("v1");
    }

    function test_register() public {
        vm.expectEmit(address(r));
        emit Registry.AgentRegistered(1, BUYER);
        vm.expectEmit(address(r));
        emit Registry.VersionAdded(1, 1, "v1");
        eq(_register(), 1, "first id");
        (address creator, address owner, address next, uint256 count) = r.agents(1);
        eq(creator, BUYER, "creator");
        eq(owner, BUYER, "owner");
        eq(next, address(0), "no offer");
        eq(count, 1, "versions");
        eq(_register(), 2, "second id");
        eq(r.agentCount(), 2, "count");
        refuse(BUYER, Registry.ZeroHash.selector);
        r.register(0);
    }

    function test_addVersion() public {
        _register();
        vm.expectEmit(address(r));
        emit Registry.VersionAdded(1, 2, "v2");
        vm.prank(BUYER);
        eq(r.addVersion(1, "v2"), 2, "number");
        (bytes32 commitment, bool revoked) = r.versions(1, 2);
        eq(commitment, "v2", "commitment");
        yes(!revoked, "usable");
        eq(r.versionOf(1, "v2"), 2, "lookup");
        refuse(BUYER, Registry.AlreadyAdded.selector);
        r.addVersion(1, "v1");
        refuse(BUYER, Registry.ZeroHash.selector);
        r.addVersion(1, 0);
        refuse(SELLER, Registry.NotAllowed.selector);
        r.addVersion(1, "v3");
        refuse(BUYER, Registry.UnknownAgent.selector);
        r.addVersion(2, "v3");
        refuse(address(0), Registry.UnknownAgent.selector);
        r.addVersion(2, "v3");
    }

    function test_revokeVersion() public {
        _register();
        refuse(SELLER, Registry.NotAllowed.selector);
        r.revokeVersion(1, 1);
        refuse(BUYER, Registry.UnknownVersion.selector);
        r.revokeVersion(1, 2);
        vm.expectEmit(address(r));
        emit Registry.VersionRevoked(1, 1);
        vm.prank(BUYER);
        r.revokeVersion(1, 1);
        (, bool revoked) = r.versions(1, 1);
        yes(revoked, "revoked");
        refuse(BUYER, Registry.AlreadyRevoked.selector);
        r.revokeVersion(1, 1);
        refuse(BUYER, Registry.AlreadyRevoked.selector);
        r.addBenchmark(1, 1, "b");
        refuse(BUYER, Registry.AlreadyAdded.selector);
        r.addVersion(1, "v1");
    }

    function test_addBenchmark() public {
        _register();
        refuse(SELLER, Registry.NotAllowed.selector);
        r.addBenchmark(1, 1, "b");
        refuse(BUYER, Registry.UnknownVersion.selector);
        r.addBenchmark(1, 0, "b");
        refuse(BUYER, Registry.ZeroHash.selector);
        r.addBenchmark(1, 1, 0);
        vm.expectEmit(address(r));
        emit Registry.BenchmarkAdded(1, 1, "b");
        vm.prank(BUYER);
        r.addBenchmark(1, 1, "b");
        yes(r.hasBenchmark(1, 1, "b"), "stored");
        refuse(BUYER, Registry.AlreadyAdded.selector);
        r.addBenchmark(1, 1, "b");
    }

    function test_transferTakesTwoSteps() public {
        _register();
        refuse(SELLER, Registry.NotAllowed.selector);
        r.offerTransfer(1, SELLER);
        refuse(BUYER, Registry.AlreadyOwner.selector);
        r.offerTransfer(1, BUYER);
        refuse(SELLER, Registry.UnknownAgent.selector);
        r.acceptTransfer(9);
        refuse(address(0), Registry.UnknownAgent.selector);
        r.acceptTransfer(9);
        refuse(SELLER, Registry.NotAllowed.selector);
        r.acceptTransfer(1);
        vm.expectEmit(address(r));
        emit Registry.TransferOffered(1, BUYER, SELLER);
        vm.prank(BUYER);
        r.offerTransfer(1, SELLER);
        vm.prank(BUYER);
        r.offerTransfer(1, address(0));
        refuse(SELLER, Registry.NotAllowed.selector);
        r.acceptTransfer(1);
        vm.prank(BUYER);
        r.offerTransfer(1, SELLER);
        refuse(STRANGER, Registry.NotAllowed.selector);
        r.acceptTransfer(1);
        vm.expectEmit(address(r));
        emit Registry.AgentTransferred(1, BUYER, SELLER);
        vm.prank(SELLER);
        r.acceptTransfer(1);
        (address creator, address owner, address next,) = r.agents(1);
        eq(creator, BUYER, "creator stays");
        eq(owner, SELLER, "owner moved");
        eq(next, address(0), "offer cleared");
        refuse(BUYER, Registry.NotAllowed.selector);
        r.addVersion(1, "v2");
        refuse(SELLER, Registry.NotAllowed.selector);
        r.acceptTransfer(1);
        vm.prank(SELLER);
        r.addVersion(1, "v2");
    }

    function testFuzz_onlyTheOwnerWrites(address who, bytes32 commitment) public {
        vm.assume(who != BUYER && commitment != 0 && commitment != "v1");
        _register();
        refuse(who, Registry.NotAllowed.selector);
        r.addVersion(1, commitment);
        vm.prank(BUYER);
        eq(r.addVersion(1, commitment), 2, "owner can");
    }

    function testFuzz_versionsAreNumberedInOrder(bytes32[] calldata list) public {
        _register();
        uint256 expected = 1;
        for (uint256 i; i < list.length; ++i) {
            if (list[i] == 0 || r.versionOf(1, list[i]) != 0) continue;
            vm.prank(BUYER);
            eq(r.addVersion(1, list[i]), ++expected, "next number");
            (bytes32 stored,) = r.versions(1, expected);
            eq(stored, list[i], "stored");
        }
        (,,, uint256 count) = r.agents(1);
        eq(count, expected, "count");
    }
}
