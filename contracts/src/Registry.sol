// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

/// Public record of who made and who owns an agent, with hashes of its versions.
/// Makes no external calls and holds no funds.
contract Registry {
    error UnknownAgent();
    error UnknownVersion();
    error NotAllowed();
    error ZeroHash();
    error AlreadyAdded();
    error AlreadyRevoked();
    error AlreadyOwner();

    event AgentRegistered(uint256 indexed id, address indexed creator);
    event VersionAdded(uint256 indexed id, uint256 indexed version, bytes32 commitment);
    event VersionRevoked(uint256 indexed id, uint256 indexed version);
    event BenchmarkAdded(uint256 indexed id, uint256 indexed version, bytes32 referenceHash);
    event TransferOffered(uint256 indexed id, address indexed owner, address indexed next);
    event AgentTransferred(uint256 indexed id, address indexed previous, address indexed owner);

    struct Agent {
        address creator;
        address owner;
        address pendingOwner;
        uint256 versionCount;
    }

    struct Version {
        bytes32 commitment;
        bool revoked;
    }

    /// Ids start at 1.
    uint256 public agentCount;
    mapping(uint256 id => Agent) public agents;
    mapping(uint256 id => mapping(uint256 version => Version)) public versions;
    /// Zero when the commitment was never added to this agent.
    mapping(uint256 id => mapping(bytes32 commitment => uint256 version)) public versionOf;
    mapping(uint256 id => mapping(uint256 version => mapping(bytes32 referenceHash => bool))) public hasBenchmark;

    modifier onlyAgentOwner(uint256 id) {
        address owner = agents[id].owner;
        if (owner == address(0)) revert UnknownAgent();
        if (msg.sender != owner) revert NotAllowed();
        _;
    }

    /// The caller becomes creator and owner. `commitment` becomes version 1.
    function register(bytes32 commitment) external returns (uint256 id) {
        id = ++agentCount;
        agents[id].creator = msg.sender;
        agents[id].owner = msg.sender;
        emit AgentRegistered(id, msg.sender);
        _addVersion(id, commitment);
    }

    function addVersion(uint256 id, bytes32 commitment) external onlyAgentOwner(id) returns (uint256 version) {
        return _addVersion(id, commitment);
    }

    /// Permanent.
    function revokeVersion(uint256 id, uint256 version) external onlyAgentOwner(id) {
        _usable(id, version).revoked = true;
        emit VersionRevoked(id, version);
    }

    function addBenchmark(uint256 id, uint256 version, bytes32 referenceHash) external onlyAgentOwner(id) {
        _usable(id, version);
        if (referenceHash == bytes32(0)) revert ZeroHash();
        if (hasBenchmark[id][version][referenceHash]) revert AlreadyAdded();
        hasBenchmark[id][version][referenceHash] = true;
        emit BenchmarkAdded(id, version, referenceHash);
    }

    /// Offering to the zero address withdraws the offer.
    function offerTransfer(uint256 id, address next) external onlyAgentOwner(id) {
        if (next == msg.sender) revert AlreadyOwner();
        agents[id].pendingOwner = next;
        emit TransferOffered(id, msg.sender, next);
    }

    function acceptTransfer(uint256 id) external {
        Agent storage a = agents[id];
        if (a.owner == address(0)) revert UnknownAgent();
        if (msg.sender != a.pendingOwner) revert NotAllowed();
        emit AgentTransferred(id, a.owner, msg.sender);
        a.owner = msg.sender;
        a.pendingOwner = address(0);
    }

    function _addVersion(uint256 id, bytes32 commitment) private returns (uint256 version) {
        if (commitment == bytes32(0)) revert ZeroHash();
        if (versionOf[id][commitment] != 0) revert AlreadyAdded();
        version = ++agents[id].versionCount;
        versions[id][version].commitment = commitment;
        versionOf[id][commitment] = version;
        emit VersionAdded(id, version, commitment);
    }

    function _usable(uint256 id, uint256 version) private view returns (Version storage v) {
        v = versions[id][version];
        if (v.commitment == bytes32(0)) revert UnknownVersion();
        if (v.revoked) revert AlreadyRevoked();
    }
}
