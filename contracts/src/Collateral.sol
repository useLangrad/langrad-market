// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

import {Guard, IERC20, Moves} from "./Base.sol";

/// Deposits that back jobs. A job can only ever cost the depositor the part locked for it.
contract Collateral is Guard {
    using Moves for IERC20;

    error ZeroAddress();
    error BadWindow();
    error BadParty();
    error BadEnd();
    error ZeroAmount();
    error ZeroHash();
    error JobExists();
    error NotAllowed();
    error WrongState();
    error TooEarly();
    error TooLate();
    error OverFree();
    error OverRoleCap();
    error OverExposure();
    error AlreadyAppealed();
    error NothingOwed();

    event Deposited(address indexed depositor, Role indexed role, uint256 amount);
    event WithdrawalRequested(address indexed depositor, Role indexed role, uint256 cooling, uint256 readyAt);
    event WithdrawalCancelled(address indexed depositor, Role indexed role, uint256 amount);
    event Withdrawn(address indexed depositor, Role indexed role, uint256 amount);
    event JobLocked(
        bytes32 indexed id,
        address indexed depositor,
        address indexed client,
        Role role,
        bytes32 order,
        uint256 exposure,
        uint256 claimEnds
    );
    event ClaimOpened(bytes32 indexed id, bytes32 evidenceHash, uint256 appealEnds, uint256 arbiterEnds);
    event ClaimAppealed(bytes32 indexed id, bytes32 evidenceHash);
    event ClaimDecided(bytes32 indexed id, bytes32 reasonHash);
    event JobClosed(bytes32 indexed id, Outcome outcome, uint256 toClient, uint256 toDepositor);
    event Collected(address indexed client, uint256 amount);

    enum Role {
        Provider,
        Seller,
        Evaluator
    }

    enum State {
        None,
        Locked,
        Claimed,
        Closed
    }

    enum Outcome {
        ReleasedByClient,
        ClaimTimeOver,
        Decided,
        ArbiterSilent
    }

    struct Account {
        uint256 free;
        uint256 locked;
        uint256 cooling;
        uint256 readyAt;
    }

    struct Job {
        address depositor;
        address client;
        Role role;
        State state;
        bool appealed;
        uint256 exposure;
        uint256 claimEnds;
        uint256 appealEnds;
        uint256 arbiterEnds;
    }

    uint256 public constant MAX_JOB_TIME = 365 days;
    uint256 public constant MAX_WINDOW = 180 days;

    IERC20 public immutable token;
    address public immutable arbiter;
    uint256 public immutable appealWindow;
    uint256 public immutable arbiterWindow;
    uint256 public immutable cooldown;

    /// Largest exposure one job may have, per role. Fixed at deployment.
    mapping(Role role => uint256) public roleCap;
    mapping(address depositor => mapping(Role role => Account)) public accounts;
    mapping(bytes32 id => Job) public jobs;
    /// Awards waiting to be collected.
    mapping(address client => uint256) public owed;

    constructor(
        IERC20 token_,
        address arbiter_,
        uint256 appealWindow_,
        uint256 arbiterWindow_,
        uint256 cooldown_,
        uint256[3] memory roleCaps
    ) {
        token_.requireToken();
        if (arbiter_ == address(0)) revert ZeroAddress();
        if (appealWindow_ == 0 || appealWindow_ > MAX_WINDOW) revert BadWindow();
        if (arbiterWindow_ == 0 || arbiterWindow_ > MAX_WINDOW) revert BadWindow();
        if (cooldown_ == 0 || cooldown_ > MAX_WINDOW) revert BadWindow();
        token = token_;
        arbiter = arbiter_;
        appealWindow = appealWindow_;
        arbiterWindow = arbiterWindow_;
        cooldown = cooldown_;
        for (uint8 i; i < 3; ++i) {
            roleCap[Role(i)] = roleCaps[i];
        }
    }

    function jobId(address depositor, bytes32 order) public view returns (bytes32) {
        return keccak256(abi.encode(block.chainid, address(this), depositor, order));
    }

    function deposit(Role role, uint256 amount) external guarded {
        if (amount == 0) revert ZeroAmount();
        accounts[msg.sender][role].free += amount;
        emit Deposited(msg.sender, role, amount);
        token.pull(msg.sender, address(this), amount);
    }

    /// A second request adds to the first and restarts the cooldown for both.
    function requestWithdrawal(Role role, uint256 amount) external guarded {
        if (amount == 0) revert ZeroAmount();
        Account storage a = accounts[msg.sender][role];
        if (amount > a.free) revert OverFree();
        a.free -= amount;
        a.cooling += amount;
        a.readyAt = block.timestamp + cooldown;
        emit WithdrawalRequested(msg.sender, role, a.cooling, a.readyAt);
    }

    function cancelWithdrawal(Role role) external guarded {
        Account storage a = accounts[msg.sender][role];
        uint256 amount = a.cooling;
        if (amount == 0) revert ZeroAmount();
        a.cooling = 0;
        a.free += amount;
        emit WithdrawalCancelled(msg.sender, role, amount);
    }

    function withdraw(Role role) external guarded {
        Account storage a = accounts[msg.sender][role];
        uint256 amount = a.cooling;
        if (amount == 0) revert ZeroAmount();
        if (block.timestamp < a.readyAt) revert TooEarly();
        a.cooling = 0;
        emit Withdrawn(msg.sender, role, amount);
        token.push(msg.sender, amount);
    }

    /// Called by the depositor, so nobody can tie up someone else's deposit.
    /// `order` is chosen by the depositor and works once per depositor.
    function lock(Role role, bytes32 order, address client, uint256 exposure, uint256 claimEnds)
        external
        guarded
        returns (bytes32 id)
    {
        if (client == address(0)) revert ZeroAddress();
        if (client == msg.sender || client == address(this)) revert BadParty();
        if (client == arbiter || msg.sender == arbiter) revert BadParty();
        if (exposure == 0) revert ZeroAmount();
        if (exposure > roleCap[role]) revert OverRoleCap();
        if (claimEnds <= block.timestamp || claimEnds > block.timestamp + MAX_JOB_TIME) revert BadEnd();
        id = jobId(msg.sender, order);
        if (jobs[id].state != State.None) revert JobExists();
        Account storage a = accounts[msg.sender][role];
        if (exposure > a.free) revert OverFree();

        a.free -= exposure;
        a.locked += exposure;
        jobs[id] = Job(msg.sender, client, role, State.Locked, false, exposure, claimEnds, 0, 0);
        emit JobLocked(id, msg.sender, client, role, order, exposure, claimEnds);
    }

    /// The client may release at any time, which also drops a claim.
    /// Anyone may release once the time to claim is over and nobody claimed.
    function release(bytes32 id) external guarded {
        Job storage j = jobs[id];
        if (j.state != State.Locked && j.state != State.Claimed) revert WrongState();
        if (msg.sender == j.client) {
            _close(id, j, Outcome.ReleasedByClient, 0);
        } else {
            if (j.state != State.Locked) revert WrongState();
            if (block.timestamp <= j.claimEnds) revert TooEarly();
            _close(id, j, Outcome.ClaimTimeOver, 0);
        }
    }

    function claim(bytes32 id, bytes32 evidenceHash) external guarded {
        Job storage j = jobs[id];
        if (j.state != State.Locked) revert WrongState();
        if (msg.sender != j.client) revert NotAllowed();
        if (evidenceHash == bytes32(0)) revert ZeroHash();
        if (block.timestamp > j.claimEnds) revert TooLate();
        j.state = State.Claimed;
        j.appealEnds = block.timestamp + appealWindow;
        j.arbiterEnds = j.appealEnds + arbiterWindow;
        emit ClaimOpened(id, evidenceHash, j.appealEnds, j.arbiterEnds);
    }

    /// The depositor's answer to a claim.
    function appeal(bytes32 id, bytes32 evidenceHash) external guarded {
        Job storage j = jobs[id];
        if (j.state != State.Claimed) revert WrongState();
        if (msg.sender != j.depositor) revert NotAllowed();
        if (j.appealed) revert AlreadyAppealed();
        if (evidenceHash == bytes32(0)) revert ZeroHash();
        if (block.timestamp > j.appealEnds) revert TooLate();
        j.appealed = true;
        emit ClaimAppealed(id, evidenceHash);
    }

    /// Possible once the depositor has answered or their time to answer is over.
    function decide(bytes32 id, uint256 toClient, bytes32 reasonHash) external guarded {
        if (msg.sender != arbiter) revert NotAllowed();
        Job storage j = jobs[id];
        if (j.state != State.Claimed) revert WrongState();
        if (toClient > j.exposure) revert OverExposure();
        if (reasonHash == bytes32(0)) revert ZeroHash();
        if (!j.appealed && block.timestamp <= j.appealEnds) revert TooEarly();
        if (block.timestamp > j.arbiterEnds) revert TooLate();
        emit ClaimDecided(id, reasonHash);
        _close(id, j, Outcome.Decided, toClient);
    }

    /// Open to anyone once the arbiter's time is over. No decision means no penalty.
    function settleSilent(bytes32 id) external guarded {
        Job storage j = jobs[id];
        if (j.state != State.Claimed) revert WrongState();
        if (block.timestamp <= j.arbiterEnds) revert TooEarly();
        _close(id, j, Outcome.ArbiterSilent, 0);
    }

    /// Open to anyone; the money only ever goes to `client`.
    function collect(address client) external guarded {
        uint256 amount = owed[client];
        if (amount == 0) revert NothingOwed();
        owed[client] = 0;
        emit Collected(client, amount);
        token.push(client, amount);
    }

    function _close(bytes32 id, Job storage j, Outcome outcome, uint256 toClient) private {
        uint256 back = j.exposure - toClient;
        Account storage a = accounts[j.depositor][j.role];
        j.state = State.Closed;
        a.locked -= j.exposure;
        a.free += back;
        owed[j.client] += toClient;
        emit JobClosed(id, outcome, toClient, back);
    }
}
