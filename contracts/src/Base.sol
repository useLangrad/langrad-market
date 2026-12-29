// SPDX-License-Identifier: MIT
pragma solidity 0.8.30;

interface IERC20 {
    function totalSupply() external view returns (uint256);
    function balanceOf(address account) external view returns (uint256);
    function allowance(address owner, address spender) external view returns (uint256);
    function transfer(address to, uint256 amount) external returns (bool);
    function transferFrom(address from, address to, uint256 amount) external returns (bool);
    function approve(address spender, uint256 amount) external returns (bool);
}

/// Token moves that either move exactly `amount` or revert.
library Moves {
    error NotAToken();
    error TransferFailed();
    error WrongAmount(uint256 expected, uint256 moved);

    function requireToken(IERC20 token) internal view {
        if (address(token).code.length == 0) revert NotAToken();
    }

    function pull(IERC20 token, address from, address to, uint256 amount) internal {
        _move(token, from, to, amount, abi.encodeCall(IERC20.transferFrom, (from, to, amount)));
    }

    function push(IERC20 token, address to, uint256 amount) internal {
        _move(token, address(this), to, amount, abi.encodeCall(IERC20.transfer, (to, amount)));
    }

    function _move(IERC20 token, address from, address to, uint256 amount, bytes memory data) private {
        uint256 fromBefore = token.balanceOf(from);
        uint256 toBefore = token.balanceOf(to);

        (bool ok, bytes memory ret) = address(token).call(data);
        if (!ok) {
            if (ret.length == 0) revert TransferFailed();
            assembly {
                revert(add(ret, 32), mload(ret))
            }
        }
        // Some tokens return nothing. The balance checks below cover those.
        if (ret.length != 0 && (ret.length < 32 || abi.decode(ret, (uint256)) != 1)) revert TransferFailed();

        uint256 fromAfter = token.balanceOf(from);
        uint256 toAfter = token.balanceOf(to);
        uint256 received = toAfter > toBefore ? toAfter - toBefore : 0;
        uint256 sent = fromBefore > fromAfter ? fromBefore - fromAfter : 0;
        if (received != amount) revert WrongAmount(amount, received);
        if (sent != amount) revert WrongAmount(amount, sent);
    }
}

abstract contract Guard {
    error Reentered();

    uint256 private _entered = 1;

    modifier guarded() {
        if (_entered != 1) revert Reentered();
        _entered = 2;
        _;
        _entered = 1;
    }
}

/// Two-step ownership, plus a guardian who can pause and do nothing else.
abstract contract Controlled is Guard {
    error NotAllowed();
    error ZeroAddress();
    error IsPaused();
    error NotPaused();

    event OwnerOffered(address indexed owner, address indexed next);
    event OwnerChanged(address indexed previous, address indexed owner);
    event GuardianChanged(address indexed previous, address indexed guardian);
    event Paused(address indexed by);
    event Unpaused(address indexed by);

    address public owner;
    address public pendingOwner;
    address public guardian;
    bool public paused;

    constructor(address owner_, address guardian_) {
        if (owner_ == address(0)) revert ZeroAddress();
        owner = owner_;
        guardian = guardian_;
        emit OwnerChanged(address(0), owner_);
        emit GuardianChanged(address(0), guardian_);
    }

    modifier onlyOwner() {
        if (msg.sender != owner) revert NotAllowed();
        _;
    }

    modifier whenNotPaused() {
        if (paused) revert IsPaused();
        _;
    }

    /// Offering to the zero address withdraws the offer.
    function transferOwnership(address next) external onlyOwner {
        pendingOwner = next;
        emit OwnerOffered(owner, next);
    }

    function acceptOwnership() external {
        if (msg.sender != pendingOwner) revert NotAllowed();
        emit OwnerChanged(owner, msg.sender);
        owner = msg.sender;
        pendingOwner = address(0);
    }

    /// The zero address means there is no guardian.
    function setGuardian(address next) external onlyOwner {
        emit GuardianChanged(guardian, next);
        guardian = next;
    }

    function pause() external whenNotPaused {
        if (msg.sender != guardian && msg.sender != owner) revert NotAllowed();
        paused = true;
        emit Paused(msg.sender);
    }

    function unpause() external onlyOwner {
        if (!paused) revert NotPaused();
        paused = false;
        emit Unpaused(msg.sender);
    }
}
