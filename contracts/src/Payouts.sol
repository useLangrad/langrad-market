// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {Controlled, IERC20, Moves} from "./Base.sol";

/// Pays lists of people from its own balance after a proposal and a separate approval.
contract Payouts is Controlled {
    using Moves for IERC20;

    error SameRole();
    error BadTreasury();
    error ZeroHash();
    error IdUsed();
    error WrongState();
    error WrongHash();
    error RolesChanged();
    error BadList();
    error PayeesNotSorted();
    error ZeroAmount();
    error OverBatchCap();
    error OverDayCap();

    event RolesSet(address indexed proposer, address indexed approver, uint256 version);
    event CapsSet(uint256 batchCap, uint256 dayCap);
    event BatchProposed(bytes32 indexed id, bytes32 hash, address indexed proposer);
    event BatchApproved(bytes32 indexed id, bytes32 hash, address indexed approver);
    event BatchCancelled(bytes32 indexed id, address indexed by);
    event BatchExecuted(bytes32 indexed id, uint256 total, uint256 count);
    event PayeePaid(bytes32 indexed id, address indexed payee, uint256 amount);
    event Withdrawn(address indexed treasury, uint256 amount);

    enum State {
        None,
        Proposed,
        Approved,
        Executed,
        Cancelled
    }

    struct Batch {
        bytes32 hash;
        uint256 rolesVersion;
        State state;
    }

    uint256 public constant MAX_PAYEES = 200;

    IERC20 public immutable token;
    address public immutable treasury;

    address public proposer;
    address public approver;
    uint256 public rolesVersion;
    uint256 public batchCap;
    uint256 public dayCap;

    mapping(bytes32 id => Batch) public batches;
    /// Day number is block.timestamp / 1 days (UTC).
    mapping(uint256 day => uint256) public spentOnDay;

    constructor(
        IERC20 token_,
        address treasury_,
        address owner_,
        address guardian_,
        address proposer_,
        address approver_,
        uint256 batchCap_,
        uint256 dayCap_
    ) Controlled(owner_, guardian_) {
        token_.requireToken();
        if (treasury_ == address(0) || treasury_ == address(this) || treasury_ == address(token_)) {
            revert BadTreasury();
        }
        token = token_;
        treasury = treasury_;
        _setRoles(proposer_, approver_);
        _setCaps(batchCap_, dayCap_);
    }

    /// Batches proposed or approved under the old roles can no longer be paid.
    function setRoles(address proposer_, address approver_) external onlyOwner {
        _setRoles(proposer_, approver_);
    }

    /// A cap of zero stops all payouts.
    function setCaps(uint256 batchCap_, uint256 dayCap_) external onlyOwner {
        _setCaps(batchCap_, dayCap_);
    }

    /// The hash covers the chain, this contract, the id and the exact list in order.
    function batchHash(bytes32 id, address[] calldata payees, uint256[] calldata amounts)
        public
        view
        returns (bytes32)
    {
        return keccak256(abi.encode(block.chainid, address(this), id, payees, amounts));
    }

    function propose(bytes32 id, bytes32 hash) external whenNotPaused {
        if (msg.sender != proposer) revert NotAllowed();
        if (hash == bytes32(0)) revert ZeroHash();
        if (batches[id].state != State.None) revert IdUsed();
        batches[id] = Batch(hash, rolesVersion, State.Proposed);
        emit BatchProposed(id, hash, msg.sender);
    }

    /// The approver repeats the hash, so they cannot approve something they did not check.
    function approve(bytes32 id, bytes32 hash) external whenNotPaused {
        if (msg.sender != approver) revert NotAllowed();
        Batch storage b = batches[id];
        if (b.state != State.Proposed) revert WrongState();
        if (b.rolesVersion != rolesVersion) revert RolesChanged();
        if (b.hash != hash) revert WrongHash();
        b.state = State.Approved;
        emit BatchApproved(id, hash, msg.sender);
    }

    /// The id stays used.
    function cancel(bytes32 id) external {
        if (msg.sender != proposer && msg.sender != approver && msg.sender != owner) revert NotAllowed();
        Batch storage b = batches[id];
        if (b.state != State.Proposed && b.state != State.Approved) revert WrongState();
        b.state = State.Cancelled;
        emit BatchCancelled(id, msg.sender);
    }

    /// Open to anyone. Pays the whole list or nothing. Payees must be in rising address order.
    function execute(bytes32 id, address[] calldata payees, uint256[] calldata amounts) external guarded whenNotPaused {
        Batch storage b = batches[id];
        if (b.state != State.Approved) revert WrongState();
        if (b.rolesVersion != rolesVersion) revert RolesChanged();
        if (payees.length == 0 || payees.length > MAX_PAYEES || payees.length != amounts.length) revert BadList();
        if (batchHash(id, payees, amounts) != b.hash) revert WrongHash();

        uint256 total;
        address previous;
        for (uint256 i; i < payees.length; ++i) {
            // Strict order also rules out duplicates and the zero address.
            if (payees[i] <= previous) revert PayeesNotSorted();
            if (amounts[i] == 0) revert ZeroAmount();
            previous = payees[i];
            total += amounts[i];
        }
        if (total > batchCap) revert OverBatchCap();
        uint256 day = block.timestamp / 1 days;
        uint256 spent = spentOnDay[day] + total;
        if (spent > dayCap) revert OverDayCap();

        spentOnDay[day] = spent;
        b.state = State.Executed;
        emit BatchExecuted(id, total, payees.length);
        for (uint256 i; i < payees.length; ++i) {
            emit PayeePaid(id, payees[i], amounts[i]);
            token.push(payees[i], amounts[i]);
        }
    }

    /// Works while paused, so funds can always be moved back to the treasury.
    function withdraw(uint256 amount) external guarded onlyOwner {
        if (amount == 0) revert ZeroAmount();
        emit Withdrawn(treasury, amount);
        token.push(treasury, amount);
    }

    function _setRoles(address proposer_, address approver_) private {
        if (proposer_ == address(0) || approver_ == address(0)) revert ZeroAddress();
        if (proposer_ == approver_) revert SameRole();
        proposer = proposer_;
        approver = approver_;
        emit RolesSet(proposer_, approver_, ++rolesVersion);
    }

    function _setCaps(uint256 batchCap_, uint256 dayCap_) private {
        batchCap = batchCap_;
        dayCap = dayCap_;
        emit CapsSet(batchCap_, dayCap_);
    }
}
