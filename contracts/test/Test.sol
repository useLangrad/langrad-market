// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {IERC20, Guard, Moves} from "../src/Base.sol";
import {Token} from "../src/Token.sol";

interface Vm {
    function warp(uint256 time) external;
    function deal(address who, uint256 balance) external;
    function chainId(uint256 id) external;
    function prank(address sender) external;
    function startPrank(address sender) external;
    function stopPrank() external;
    function assume(bool condition) external pure;
    function expectRevert() external;
    function expectRevert(bytes4 selector) external;
    function expectRevert(bytes calldata data) external;
    function expectEmit() external;
    function expectEmit(address emitter) external;
}

abstract contract Test {
    Vm internal constant vm = Vm(0x7109709ECfa91a80626fF3989D68f67F5b1DD12D);

    uint256 internal constant START = 1_800_000_000;
    uint256 internal constant SUPPLY = 1_000_000 ether;

    address internal constant HOLDER = address(0xA001);
    address internal constant TREASURY = address(0xA002);
    address internal constant OWNER = address(0xA003);
    address internal constant GUARDIAN = address(0xA004);
    address internal constant PROPOSER = address(0xA005);
    address internal constant APPROVER = address(0xA006);
    address internal constant APPROVER2 = address(0xA007);
    address internal constant ARBITER = address(0xA008);
    address internal constant BUYER = address(0xB001);
    address internal constant SELLER = address(0xB002);
    address internal constant STRANGER = address(0xB003);

    error NotEqual(string what, uint256 left, uint256 right);
    error NotTrue(string what);

    function eq(uint256 left, uint256 right, string memory what) internal pure {
        if (left != right) revert NotEqual(what, left, right);
    }

    function eq(address left, address right, string memory what) internal pure {
        if (left != right) revert NotEqual(what, uint160(left), uint160(right));
    }

    function eq(bytes32 left, bytes32 right, string memory what) internal pure {
        if (left != right) revert NotEqual(what, uint256(left), uint256(right));
    }

    function yes(bool value, string memory what) internal pure {
        if (!value) revert NotTrue(what);
    }

    function bound(uint256 x, uint256 low, uint256 high) internal pure returns (uint256) {
        return low + x % (high - low + 1);
    }

    /// The next call comes from `who` and must fail with exactly this error.
    function refuse(address who, bytes4 selector) internal {
        vm.expectRevert(selector);
        vm.prank(who);
    }

    function refuseAmount(address who, uint256 expected, uint256 moved) internal {
        vm.expectRevert(abi.encodeWithSelector(Moves.WrongAmount.selector, expected, moved));
        vm.prank(who);
    }

    function newToken() internal returns (Token) {
        return new Token("Test", "TST", SUPPLY, HOLDER);
    }

    function give(IERC20 token, address to, uint256 amount) internal {
        vm.prank(HOLDER);
        token.transfer(to, amount);
    }
}

/// A token that misbehaves on request.
contract BadToken {
    enum Mode {
        Good,
        ReturnsNothing,
        ReturnsFalse,
        ReturnsShort,
        MovesNothing,
        TakesFee,
        TakesExtra,
        RevertsEmpty,
        Reenters,
        Blocks
    }

    Mode public mode;
    address public target;
    bytes public data;
    address public blocked;
    bool public tried;
    bool public gotIn;
    bytes4 public reentryError;

    uint256 public totalSupply;
    mapping(address => uint256) public balanceOf;
    mapping(address => mapping(address => uint256)) public allowance;

    constructor(address holder, uint256 supply) {
        balanceOf[holder] = supply;
        totalSupply = supply;
    }

    function set(Mode mode_) external {
        mode = mode_;
    }

    function reenter(address target_, bytes calldata data_) external {
        mode = Mode.Reenters;
        target = target_;
        data = data_;
        tried = false;
        gotIn = false;
        reentryError = 0;
    }

    function block_(address who) external {
        mode = Mode.Blocks;
        blocked = who;
    }

    function approve(address spender, uint256 amount) external returns (bool) {
        allowance[msg.sender][spender] = amount;
        return true;
    }

    function transfer(address to, uint256 amount) external returns (bool) {
        return _move(msg.sender, to, amount);
    }

    function transferFrom(address from, address to, uint256 amount) external returns (bool) {
        allowance[from][msg.sender] -= amount;
        return _move(from, to, amount);
    }

    function burn(uint256 amount) external {
        if (mode == Mode.MovesNothing) return;
        if (mode == Mode.Reenters) _reenter();
        balanceOf[msg.sender] -= amount;
        // A "burn" that only parks the tokens elsewhere.
        if (mode == Mode.TakesFee) balanceOf[address(0xdead)] += amount;
        else totalSupply -= amount;
        if (mode == Mode.TakesExtra) balanceOf[msg.sender] -= 1;
    }

    function _move(address from, address to, uint256 amount) private returns (bool) {
        if (mode == Mode.ReturnsFalse) return false;
        if (mode == Mode.MovesNothing) return true;
        if (mode == Mode.RevertsEmpty || (mode == Mode.Blocks && to == blocked)) {
            assembly {
                revert(0, 0)
            }
        }
        if (mode == Mode.Reenters) _reenter();
        balanceOf[from] -= amount;
        balanceOf[to] += mode == Mode.TakesFee ? amount - 1 : amount;
        if (mode == Mode.TakesExtra) balanceOf[from] -= 1;
        if (mode == Mode.ReturnsNothing) {
            assembly {
                return(0, 0)
            }
        }
        if (mode == Mode.ReturnsShort) {
            assembly {
                mstore(0, not(0))
                return(0, 1)
            }
        }
        return true;
    }

    function _reenter() private {
        if (tried) return;
        tried = true;
        bytes memory ret;
        (gotIn, ret) = target.call(data);
        if (!gotIn && ret.length >= 4) reentryError = bytes4(ret);
    }
}

abstract contract BadTokenTest is Test {
    BadToken internal bad;

    function stoppedReentry() internal view {
        yes(bad.tried(), "tried to reenter");
        yes(!bad.gotIn(), "reentry stopped");
        yes(bad.reentryError() == Guard.Reentered.selector, "stopped by the guard");
    }
}
