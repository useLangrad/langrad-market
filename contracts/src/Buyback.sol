// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {Controlled, IERC20, Moves} from "./Base.sol";

interface IBurnable is IERC20 {
    function burn(uint256 amount) external;
}

/// Burns tokens it already holds, after a proposal, two approvals and a delay.
/// Buying happens elsewhere. The only way tokens leave this contract is by being burned.
contract Buyback is Controlled {
    using Moves for IERC20;

    error SameRole();
    error BadDelay();
    error Disabled();
    error NoChange();
    error PeriodUsed();
    error NoSurplus();
    error ZeroAmount();
    error ZeroHash();
    error OverSurplus();
    error OverSpendCap();
    error OverBurnCap();
    error WrongState();
    error RolesChanged();
    error AlreadyApproved();
    error TooEarly();
    error TooLate();
    error BalanceTooLow();
    error WrongBurn();

    event EnabledSet(bool enabled);
    event RolesSet(address indexed proposer, address indexed approverA, address indexed approverB, uint256 version);
    event CapsSet(uint256 spendCap, uint256 burnCap);
    event ProposalCreated(
        uint256 indexed period, uint256 maxSpend, int256 surplus, uint256 burnAmount, bytes32 evidenceHash
    );
    event ProposalApproved(uint256 indexed period, address indexed approver, uint256 approvals);
    event ProposalReady(uint256 indexed period, uint256 readyAt, uint256 expiresAt);
    event ProposalCancelled(uint256 indexed period, address indexed by);
    event Burned(uint256 indexed period, uint256 amount, uint256 supplyBefore, uint256 supplyAfter);

    enum State {
        None,
        Proposed,
        Approved,
        Executed,
        Cancelled
    }

    /// `maxSpend` and `surplus` share one money unit; `burnAmount` is in token base units.
    struct Proposal {
        uint256 maxSpend;
        int256 surplus;
        uint256 burnAmount;
        bytes32 evidenceHash;
        uint256 rolesVersion;
        uint256 readyAt;
        address firstApprover;
        State state;
    }

    uint256 public constant MIN_DELAY = 1 days;
    uint256 public constant MAX_DELAY = 30 days;
    uint256 public constant EXECUTION_WINDOW = 30 days;

    IBurnable public immutable token;
    uint256 public immutable delay;

    bool public enabled;
    address public proposer;
    address public approverA;
    address public approverB;
    uint256 public rolesVersion;
    uint256 public spendCap;
    uint256 public burnCap;

    /// A period is used up by its first proposal, even if that one is cancelled or expires.
    mapping(uint256 period => Proposal) public proposals;

    constructor(
        IBurnable token_,
        address owner_,
        address guardian_,
        address proposer_,
        address approverA_,
        address approverB_,
        uint256 delay_,
        uint256 spendCap_,
        uint256 burnCap_
    ) Controlled(owner_, guardian_) {
        IERC20(token_).requireToken();
        if (delay_ < MIN_DELAY || delay_ > MAX_DELAY) revert BadDelay();
        token = token_;
        delay = delay_;
        _setRoles(proposer_, approverA_, approverB_);
        _setCaps(spendCap_, burnCap_);
    }

    modifier whenActive() {
        if (!enabled) revert Disabled();
        if (paused) revert IsPaused();
        _;
    }

    function setEnabled(bool on) external onlyOwner {
        if (enabled == on) revert NoChange();
        enabled = on;
        emit EnabledSet(on);
    }

    /// Open proposals made under the old roles can no longer be executed.
    function setRoles(address proposer_, address approverA_, address approverB_) external onlyOwner {
        _setRoles(proposer_, approverA_, approverB_);
    }

    function setCaps(uint256 spendCap_, uint256 burnCap_) external onlyOwner {
        _setCaps(spendCap_, burnCap_);
    }

    function propose(uint256 period, uint256 maxSpend, int256 surplus, uint256 burnAmount, bytes32 evidenceHash)
        external
        whenActive
    {
        if (msg.sender != proposer) revert NotAllowed();
        if (proposals[period].state != State.None) revert PeriodUsed();
        if (surplus <= 0) revert NoSurplus();
        if (maxSpend == 0 || burnAmount == 0) revert ZeroAmount();
        if (evidenceHash == bytes32(0)) revert ZeroHash();
        // Safe cast: surplus is positive here.
        // forge-lint: disable-next-line(unsafe-typecast)
        if (maxSpend > uint256(surplus)) revert OverSurplus();
        _checkCaps(maxSpend, burnAmount);
        proposals[period] =
            Proposal(maxSpend, surplus, burnAmount, evidenceHash, rolesVersion, 0, address(0), State.Proposed);
        emit ProposalCreated(period, maxSpend, surplus, burnAmount, evidenceHash);
    }

    /// The delay starts at the second approval.
    function approve(uint256 period) external whenActive {
        if (msg.sender != approverA && msg.sender != approverB) revert NotAllowed();
        Proposal storage p = proposals[period];
        if (p.state != State.Proposed) revert WrongState();
        if (p.rolesVersion != rolesVersion) revert RolesChanged();
        if (p.firstApprover == msg.sender) revert AlreadyApproved();
        if (p.firstApprover == address(0)) {
            p.firstApprover = msg.sender;
            emit ProposalApproved(period, msg.sender, 1);
        } else {
            p.state = State.Approved;
            p.readyAt = block.timestamp + delay;
            emit ProposalApproved(period, msg.sender, 2);
            emit ProposalReady(period, p.readyAt, p.readyAt + EXECUTION_WINDOW);
        }
    }

    function cancel(uint256 period) external {
        if (msg.sender != proposer && msg.sender != approverA && msg.sender != approverB && msg.sender != owner) {
            revert NotAllowed();
        }
        Proposal storage p = proposals[period];
        if (p.state != State.Proposed && p.state != State.Approved) revert WrongState();
        p.state = State.Cancelled;
        emit ProposalCancelled(period, msg.sender);
    }

    /// Open to anyone once approved and the delay is over.
    function execute(uint256 period) external guarded whenActive {
        Proposal storage p = proposals[period];
        if (p.state != State.Approved) revert WrongState();
        if (p.rolesVersion != rolesVersion) revert RolesChanged();
        if (block.timestamp < p.readyAt) revert TooEarly();
        if (block.timestamp > p.readyAt + EXECUTION_WINDOW) revert TooLate();
        // The caps may have been lowered since the proposal.
        _checkCaps(p.maxSpend, p.burnAmount);

        uint256 amount = p.burnAmount;
        uint256 supplyBefore = token.totalSupply();
        uint256 balanceBefore = token.balanceOf(address(this));
        if (balanceBefore < amount) revert BalanceTooLow();

        p.state = State.Executed;
        token.burn(amount);

        uint256 supplyAfter = token.totalSupply();
        if (supplyAfter > supplyBefore || supplyBefore - supplyAfter != amount) revert WrongBurn();
        if (token.balanceOf(address(this)) != balanceBefore - amount) revert WrongBurn();
        emit Burned(period, amount, supplyBefore, supplyAfter);
    }

    function _checkCaps(uint256 maxSpend, uint256 burnAmount) private view {
        if (maxSpend > spendCap) revert OverSpendCap();
        if (burnAmount > burnCap) revert OverBurnCap();
    }

    function _setRoles(address proposer_, address approverA_, address approverB_) private {
        if (proposer_ == address(0) || approverA_ == address(0) || approverB_ == address(0)) revert ZeroAddress();
        if (proposer_ == approverA_ || proposer_ == approverB_ || approverA_ == approverB_) revert SameRole();
        proposer = proposer_;
        approverA = approverA_;
        approverB = approverB_;
        emit RolesSet(proposer_, approverA_, approverB_, ++rolesVersion);
    }

    function _setCaps(uint256 spendCap_, uint256 burnCap_) private {
        spendCap = spendCap_;
        burnCap = burnCap_;
        emit CapsSet(spendCap_, burnCap_);
    }
}
