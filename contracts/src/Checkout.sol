// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {Guard, IERC20, Moves} from "./Base.sol";

/// Moves a payment straight from the payer to the treasury and records it once.
contract Checkout is Guard {
    using Moves for IERC20;

    error BadTreasury();
    error ZeroAmount();
    error Expired();
    error AlreadyPaid();

    event Paid(bytes32 indexed order, address indexed payer, uint256 amount, uint256 expiry);

    IERC20 public immutable token;
    address public immutable treasury;

    /// Keyed by payer too, so nobody can use up another person's order.
    mapping(address payer => mapping(bytes32 order => bool)) public paid;

    constructor(IERC20 token_, address treasury_) {
        token_.requireToken();
        if (treasury_ == address(0) || treasury_ == address(this) || treasury_ == address(token_)) {
            revert BadTreasury();
        }
        token = token_;
        treasury = treasury_;
    }

    /// The last valid second is `expiry` itself.
    function pay(bytes32 order, uint256 amount, uint256 expiry) external guarded {
        if (amount == 0) revert ZeroAmount();
        if (block.timestamp > expiry) revert Expired();
        if (paid[msg.sender][order]) revert AlreadyPaid();

        paid[msg.sender][order] = true;
        emit Paid(order, msg.sender, amount, expiry);
        token.pull(msg.sender, treasury, amount);
    }
}
