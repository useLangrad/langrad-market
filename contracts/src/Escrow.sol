// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {Guard, IERC20, Moves} from "./Base.sol";

/// Holds a buyer's payment for one job until it is released, refunded or split.
/// Ending a job only credits `owed`; `withdraw` moves the tokens. That way a token that
/// refuses one party cannot block the other.
contract Escrow is Guard {
    using Moves for IERC20;

    error ZeroAddress();
    error BadWindow();
    error BadParty();
    error BadDeadline();
    error ZeroAmount();
    error ZeroHash();
    error JobExists();
    error NotAllowed();
    error WrongState();
    error TooEarly();
    error TooLate();
    error OverAmount();
    error NothingOwed();

    event JobOpened(
        bytes32 indexed id,
        address indexed buyer,
        address indexed seller,
        bytes32 order,
        uint256 amount,
        uint256 deadline,
        bytes32 payloadHash
    );
    event JobDelivered(bytes32 indexed id, bytes32 resultHash, uint256 reviewEnds);
    event JobDisputed(bytes32 indexed id, bytes32 evidenceHash, uint256 arbiterEnds);
    event JobClosed(bytes32 indexed id, Outcome outcome, uint256 toBuyer, uint256 toSeller);
    event DisputeDecided(bytes32 indexed id, bytes32 reasonHash);
    event Withdrawn(address indexed account, uint256 amount);

    enum State {
        None,
        Open,
        Delivered,
        Disputed,
        Closed
    }

    enum Outcome {
        Released,
        RefundedBySeller,
        RefundedLate,
        ClaimedBySeller,
        Decided,
        ArbiterSilent
    }

    struct Job {
        address buyer;
        address seller;
        uint256 amount;
        uint256 deadline;
        bytes32 payloadHash;
        bytes32 resultHash;
        /// Delivered: last second to dispute. Disputed: last second for the arbiter.
        uint256 windowEnds;
        State state;
    }

    /// Guards against a deadline given in milliseconds, which would lock funds for ages.
    uint256 public constant MAX_JOB_TIME = 365 days;
    uint256 public constant MAX_WINDOW = 180 days;

    IERC20 public immutable token;
    address public immutable arbiter;
    uint256 public immutable reviewWindow;
    uint256 public immutable arbiterWindow;

    mapping(bytes32 id => Job) public jobs;
    mapping(address account => uint256) public owed;

    constructor(IERC20 token_, address arbiter_, uint256 reviewWindow_, uint256 arbiterWindow_) {
        token_.requireToken();
        if (arbiter_ == address(0)) revert ZeroAddress();
        if (reviewWindow_ == 0 || reviewWindow_ > MAX_WINDOW) revert BadWindow();
        if (arbiterWindow_ == 0 || arbiterWindow_ > MAX_WINDOW) revert BadWindow();
        token = token_;
        arbiter = arbiter_;
        reviewWindow = reviewWindow_;
        arbiterWindow = arbiterWindow_;
    }

    function jobId(address buyer, bytes32 order) public view returns (bytes32) {
        return keccak256(abi.encode(block.chainid, address(this), buyer, order));
    }

    /// `order` is chosen by the buyer and works once per buyer, so a repeated call cannot pay twice.
    function open(bytes32 order, address seller, uint256 amount, uint256 deadline, bytes32 payloadHash)
        external
        guarded
        returns (bytes32 id)
    {
        if (seller == address(0)) revert ZeroAddress();
        if (seller == msg.sender || seller == address(this)) revert BadParty();
        if (seller == arbiter || msg.sender == arbiter) revert BadParty();
        if (amount == 0) revert ZeroAmount();
        if (payloadHash == bytes32(0)) revert ZeroHash();
        if (deadline <= block.timestamp || deadline > block.timestamp + MAX_JOB_TIME) revert BadDeadline();
        id = jobId(msg.sender, order);
        if (jobs[id].state != State.None) revert JobExists();

        jobs[id] = Job(msg.sender, seller, amount, deadline, payloadHash, bytes32(0), 0, State.Open);
        emit JobOpened(id, msg.sender, seller, order, amount, deadline, payloadHash);
        token.pull(msg.sender, address(this), amount);
    }

    /// Buyer pays the seller in full. Also ends a dispute.
    function release(bytes32 id) external guarded {
        Job storage j = _live(id);
        if (msg.sender != j.buyer) revert NotAllowed();
        _close(id, j, Outcome.Released, j.amount);
    }

    /// Seller gives everything back. Also ends a dispute.
    function refund(bytes32 id) external guarded {
        Job storage j = _live(id);
        if (msg.sender != j.seller) revert NotAllowed();
        _close(id, j, Outcome.RefundedBySeller, 0);
    }

    function deliver(bytes32 id, bytes32 resultHash) external guarded {
        Job storage j = jobs[id];
        if (j.state != State.Open) revert WrongState();
        if (msg.sender != j.seller) revert NotAllowed();
        if (resultHash == bytes32(0)) revert ZeroHash();
        if (block.timestamp > j.deadline) revert TooLate();
        j.state = State.Delivered;
        j.resultHash = resultHash;
        j.windowEnds = block.timestamp + reviewWindow;
        emit JobDelivered(id, resultHash, j.windowEnds);
    }

    /// Open to anyone; the money goes to the buyer.
    function refundLate(bytes32 id) external guarded {
        Job storage j = jobs[id];
        if (j.state != State.Open) revert WrongState();
        if (block.timestamp <= j.deadline) revert TooEarly();
        _close(id, j, Outcome.RefundedLate, 0);
    }

    function dispute(bytes32 id, bytes32 evidenceHash) external guarded {
        Job storage j = jobs[id];
        if (j.state != State.Delivered) revert WrongState();
        if (msg.sender != j.buyer) revert NotAllowed();
        if (evidenceHash == bytes32(0)) revert ZeroHash();
        if (block.timestamp > j.windowEnds) revert TooLate();
        j.state = State.Disputed;
        j.windowEnds = block.timestamp + arbiterWindow;
        emit JobDisputed(id, evidenceHash, j.windowEnds);
    }

    /// Open to anyone; the money goes to the seller.
    function claim(bytes32 id) external guarded {
        Job storage j = jobs[id];
        if (j.state != State.Delivered) revert WrongState();
        if (block.timestamp <= j.windowEnds) revert TooEarly();
        _close(id, j, Outcome.ClaimedBySeller, j.amount);
    }

    /// The buyer gets whatever the seller does not.
    function decide(bytes32 id, uint256 toSeller, bytes32 reasonHash) external guarded {
        if (msg.sender != arbiter) revert NotAllowed();
        Job storage j = jobs[id];
        if (j.state != State.Disputed) revert WrongState();
        if (toSeller > j.amount) revert OverAmount();
        if (reasonHash == bytes32(0)) revert ZeroHash();
        if (block.timestamp > j.windowEnds) revert TooLate();
        emit DisputeDecided(id, reasonHash);
        _close(id, j, Outcome.Decided, toSeller);
    }

    /// Open to anyone once the arbiter's time is over: half each, an odd unit goes to the buyer.
    function settleSilent(bytes32 id) external guarded {
        Job storage j = jobs[id];
        if (j.state != State.Disputed) revert WrongState();
        if (block.timestamp <= j.windowEnds) revert TooEarly();
        _close(id, j, Outcome.ArbiterSilent, j.amount / 2);
    }

    /// Open to anyone; the money only ever goes to `account`.
    function withdraw(address account) external guarded {
        uint256 amount = owed[account];
        if (amount == 0) revert NothingOwed();
        owed[account] = 0;
        emit Withdrawn(account, amount);
        token.push(account, amount);
    }

    function _live(bytes32 id) private view returns (Job storage j) {
        j = jobs[id];
        if (j.state == State.None || j.state == State.Closed) revert WrongState();
    }

    function _close(bytes32 id, Job storage j, Outcome outcome, uint256 toSeller) private {
        uint256 toBuyer = j.amount - toSeller;
        j.state = State.Closed;
        owed[j.seller] += toSeller;
        owed[j.buyer] += toBuyer;
        emit JobClosed(id, outcome, toBuyer, toSeller);
    }
}
