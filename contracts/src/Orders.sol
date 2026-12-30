// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {Controlled, IERC20, Moves} from "./Base.sol";

/// Holds what a person paid for a model made to order, in ETH or in the token,
/// until the model is delivered or the money goes back.
contract Orders is Controlled {
    using Moves for IERC20;

    error BadTreasury();
    error BadWait();
    error NoToken();
    error ZeroAmount();
    error Expired();
    error AlreadyPaid();
    error NotOpen();
    error TooEarly();
    error NothingOwed();
    error SendFailed();

    event BuilderChanged(address indexed previous, address indexed builder);
    event Paid(bytes32 indexed order, address indexed payer, bool inToken, uint256 amount, uint256 expiry);
    event Delivered(bytes32 indexed order, address indexed payer, bytes32 result);
    event Refunded(bytes32 indexed order, address indexed payer, uint256 amount);
    event Withdrawn(address indexed account, bool inToken, uint256 amount);

    enum State {
        None,
        Paid,
        Delivered,
        Refunded
    }

    struct Order {
        uint256 amount;
        uint64 paidAt;
        bool inToken;
        State state;
    }

    uint256 public constant SHORTEST_WAIT = 1 hours;
    uint256 public constant LONGEST_WAIT = 30 days;

    /// The zero address means that only ETH is taken.
    IERC20 public immutable token;
    address public immutable treasury;
    /// After this many seconds without a delivery, anyone can send the money back.
    uint256 public immutable wait;
    /// Says that an order was delivered, and can pay one back at any time.
    address public builder;

    /// Keyed by payer too, so nobody can use up another person's order.
    mapping(address payer => mapping(bytes32 order => Order)) public orders;
    mapping(address account => uint256) public owedEth;
    mapping(address account => uint256) public owedTokens;

    constructor(IERC20 token_, address treasury_, address owner_, address guardian_, address builder_, uint256 wait_)
        Controlled(owner_, guardian_)
    {
        if (address(token_) != address(0)) token_.requireToken();
        if (treasury_ == address(0) || treasury_ == address(this) || treasury_ == address(token_)) {
            revert BadTreasury();
        }
        if (builder_ == address(0)) revert ZeroAddress();
        if (wait_ < SHORTEST_WAIT || wait_ > LONGEST_WAIT) revert BadWait();
        token = token_;
        treasury = treasury_;
        wait = wait_;
        builder = builder_;
        emit BuilderChanged(address(0), builder_);
    }

    function setBuilder(address next) external onlyOwner {
        if (next == address(0)) revert ZeroAddress();
        emit BuilderChanged(builder, next);
        builder = next;
    }

    /// Pays an order with the ETH sent along. The last valid second is `expiry` itself.
    function pay(bytes32 order, uint256 expiry) external payable guarded whenNotPaused {
        _open(order, msg.value, expiry, false);
    }

    /// Pays an order with tokens that were approved before.
    function payToken(bytes32 order, uint256 amount, uint256 expiry) external guarded whenNotPaused {
        if (address(token) == address(0)) revert NoToken();
        _open(order, amount, expiry, true);
        token.pull(msg.sender, address(this), amount);
    }

    /// The model was made: the money now belongs to the treasury.
    function deliver(address payer, bytes32 order, bytes32 result) external guarded {
        if (msg.sender != builder) revert NotAllowed();
        Order storage o = _close(payer, order, State.Delivered);
        _owe(treasury, o);
        emit Delivered(order, payer, result);
    }

    /// The money goes back to the payer. The builder may do this at any time,
    /// everybody else once the wait is over. A pause does not stop it.
    function refund(address payer, bytes32 order) external guarded {
        Order storage o = orders[payer][order];
        if (msg.sender != builder && block.timestamp <= o.paidAt + wait) revert TooEarly();
        _close(payer, order, State.Refunded);
        _owe(payer, o);
        emit Refunded(order, payer, o.amount);
    }

    /// Sends the ETH owed to `account`. Anyone may call it; the money only goes there.
    function withdraw(address account) external guarded {
        uint256 amount = owedEth[account];
        if (amount == 0) revert NothingOwed();
        owedEth[account] = 0;
        emit Withdrawn(account, false, amount);
        (bool ok,) = account.call{value: amount}("");
        if (!ok) revert SendFailed();
    }

    /// The same for tokens.
    function withdrawTokens(address account) external guarded {
        uint256 amount = owedTokens[account];
        if (amount == 0) revert NothingOwed();
        owedTokens[account] = 0;
        emit Withdrawn(account, true, amount);
        token.push(account, amount);
    }

    function _open(bytes32 order, uint256 amount, uint256 expiry, bool inToken) private {
        if (amount == 0) revert ZeroAmount();
        if (block.timestamp > expiry) revert Expired();
        Order storage o = orders[msg.sender][order];
        if (o.state != State.None) revert AlreadyPaid();
        orders[msg.sender][order] = Order(amount, uint64(block.timestamp), inToken, State.Paid);
        emit Paid(order, msg.sender, inToken, amount, expiry);
    }

    function _close(address payer, bytes32 order, State next) private returns (Order storage o) {
        o = orders[payer][order];
        if (o.state != State.Paid) revert NotOpen();
        o.state = next;
    }

    function _owe(address account, Order storage o) private {
        if (o.inToken) owedTokens[account] += o.amount;
        else owedEth[account] += o.amount;
    }
}
