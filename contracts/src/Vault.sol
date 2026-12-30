// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {Guard, IERC20, Moves} from "./Base.sol";

/// Takes a payment in the token and sends all of it to the burn address, in the same call.
/// The contract never holds a token, has no owner, and nothing in it can be changed or paused.
/// It only counts: what each payer burned, and for what. What a payment buys is decided
/// outside, by whoever reads these counts.
contract Vault is Guard {
    using Moves for IERC20;

    error ZeroAmount();
    error ZeroReason();
    error Expired();

    /// `reason` names what the payer paid for. It is chosen by the one who sells it.
    event Burned(address indexed payer, bytes32 indexed reason, uint256 amount, uint256 payerTotal, uint256 total);

    /// Nobody has the key of this address. A token sent there cannot move again.
    address public constant BURN = 0x000000000000000000000000000000000000dEaD;

    IERC20 public immutable token;

    /// All tokens burned through this contract.
    uint256 public total;
    /// What one payer burned in all, and what they burned for one reason.
    mapping(address payer => uint256) public burned;
    mapping(address payer => mapping(bytes32 reason => uint256)) public paid;

    constructor(IERC20 token_) {
        token_.requireToken();
        token = token_;
    }

    /// Burns `amount` of the caller's tokens for `reason`. The caller must have allowed this
    /// contract to take them. Refused after `expiry`, so that a price named earlier cannot be
    /// paid much later. Paying twice for one reason adds up.
    function burn(bytes32 reason, uint256 amount, uint256 expiry) external guarded {
        if (amount == 0) revert ZeroAmount();
        if (reason == bytes32(0)) revert ZeroReason();
        if (block.timestamp > expiry) revert Expired();

        total += amount;
        uint256 payerTotal = burned[msg.sender] += amount;
        paid[msg.sender][reason] += amount;

        token.pull(msg.sender, BURN, amount);
        emit Burned(msg.sender, reason, amount, payerTotal, total);
    }
}
