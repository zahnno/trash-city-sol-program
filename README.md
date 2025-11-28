# Trash City Staking Program

A Solana staking program built with Anchor that allows users to stake Gorbagio NFTs and earn $SCRAP tokens as rewards. The program implements a time-locked staking mechanism with multiple lock periods and bonus rewards for longer commitments.

## Overview

This program enables NFT holders to:
- Stake their Gorbagio NFTs for a chosen lock period (1 day, 1 week, or 1 month)
- Earn $SCRAP tokens as staking rewards
- Claim rewards periodically during the lock period
- Receive completion bonuses when unstaking after the lock period expires
- Accumulate builder points based on staking duration and lock type

## Key Features

### 🔒 Time-Locked Staking
- **Hard Lock**: NFTs cannot be unstaked before the lock period completes
- Three lock options:
  - **1 Day**: 1.0x reward multiplier
  - **1 Week**: 1.4x reward multiplier + 10% completion bonus
  - **1 Month**: 2.0x reward multiplier + 25% completion bonus

### 💰 Reward System
- **Base Rate**: Configurable base reward rate per NFT per day (no decay)
- **Term Multipliers**: Longer lock periods earn higher rewards
- **Completion Bonuses**: Additional rewards for completing the full lock period
- **Treasury Skim**: A percentage of rewards goes to the treasury (configurable)

### 🏆 Builder Points
- Points are earned based on staking duration and lock type
- Longer lock periods earn points at a higher rate:
  - 1 Day: 1.0x multiplier
  - 1 Week: 1.3x multiplier
  - 1 Month: 1.7x multiplier

### 🛡️ Security Features
- **Collection Verification**: Optional Metaplex verified collection check for Gorbagio NFTs
- **Hard Cap**: Maximum total supply of $SCRAP tokens (1 billion tokens with 9 decimals)
- **Minimum Claim Interval**: Prevents spam claims with configurable minimum time between claims
- **PDA-Based Escrow**: NFTs are held in program-controlled vaults using PDAs

## Program Instructions

### `initialize_global`
Initializes the global state of the staking program.

**Parameters:**
- `params`: Global configuration parameters
  - `base_rate_r0`: Base reward rate per NFT per day (in base units)
  - `min_claim_secs`: Minimum seconds between claims (e.g., 86,400 = 1 day)
  - `treasury_skim_bp`: Treasury skim percentage in basis points (e.g., 200 = 2%)
- `mint_auth_bump`: Bump seed for the mint authority PDA

**Accounts:**
- Admin (signer)
- SCRAP mint account
- Treasury account
- Global state PDA

### `stake`
Stakes a Gorbagio NFT for a chosen lock period.

**Parameters:**
- `lock_type`: The lock period type (`OneDay`, `OneWeek`, or `OneMonth`)

**Process:**
1. Verifies the NFT belongs to the verified Gorbagio collection (if enabled)
2. Ensures the user owns exactly 1 token of the NFT mint
3. Creates a stake account tracking the staking details
4. Transfers the NFT to a program-controlled escrow vault
5. Sets the lock expiration timestamp based on the chosen lock type

**Accounts:**
- Owner (signer)
- NFT mint
- User's NFT token account
- Vault NFT token account (PDA-controlled)
- Stake account PDA
- NFT metadata account (for collection verification)

### `claim`
Claims accrued $SCRAP rewards. Can be called multiple times during the lock period.

**Requirements:**
- Must be called by the stake owner
- Must wait at least `min_claim_secs` since the last claim

**Process:**
1. Calculates rewards since the last claim based on lock type multiplier
2. Splits rewards between user and treasury
3. Mints $SCRAP tokens to user and treasury accounts
4. Updates stake account with new claim timestamp and total claimed amount
5. Accumulates builder points based on time staked and lock type

**Accounts:**
- Owner (signer)
- Stake account
- SCRAP mint
- User's SCRAP token account
- Treasury's SCRAP token account
- Mint authority PDA

### `unstake`
Unstakes the NFT and claims final rewards. **Only available after the lock period expires.**

**Requirements:**
- Must be called by the stake owner
- Current timestamp must be >= `locked_until` timestamp

**Process:**
1. Calculates base rewards since last claim
2. Applies completion bonus based on lock type:
   - 1 Day: 0% bonus
   - 1 Week: 10% bonus
   - 1 Month: 25% bonus
3. Mints final rewards to user and treasury
4. Transfers NFT back to the user
5. Closes the stake account PDA

**Accounts:**
- Owner (signer)
- NFT mint
- Stake account
- User's NFT token account (to receive NFT)
- Vault NFT token account (holding the staked NFT)
- SCRAP mint and token accounts
- Mint authority PDA

### `admin_set_params`
Admin-only function to update global parameters.

**Parameters:**
- `params`: New global parameters (same structure as initialization)

**Accounts:**
- Admin (signer)
- Global state

## Reward Calculation

### Base Reward Formula
```
effective_rate_per_day = base_rate_r0 × term_multiplier_bp / 10,000
reward = effective_rate_per_day × delta_seconds / SECS_PER_DAY
```

### Term Multipliers
- **1 Day**: 10,000 bp (1.0x)
- **1 Week**: 14,000 bp (1.4x)
- **1 Month**: 20,000 bp (2.0x)

### Completion Bonuses (on unstake)
- **1 Day**: 0%
- **1 Week**: 10%
- **1 Month**: 25%

### Treasury Split
Rewards are split between user and treasury:
- User receives: `reward × (1 - treasury_skim_bp / 10,000)`
- Treasury receives: `reward × treasury_skim_bp / 10,000`

## Configuration Constants

The program includes several configurable constants:

- **`SCRAP_MINT_STR`**: The $SCRAP token mint address
- **`GORBAGIO_COLLECTION_MINT_STR`**: The verified Gorbagio collection mint address
- **`REQUIRE_COLLECTION_VERIFY`**: Whether to enforce collection verification (default: `true`)
- **`HARD_CAP_BASE_UNITS`**: Maximum total supply (1 billion tokens × 10^9 decimals)

## State Accounts

### GlobalState
Stores global program configuration:
- Admin address
- SCRAP mint address
- Treasury address
- Start time
- Base reward rate
- Minimum claim interval
- Treasury skim percentage
- Total minted tokens
- Hard cap limit
- PDA bumps

### StakeAccount
Tracks individual staking positions:
- Owner address
- NFT mint address
- Lock type
- Staking timestamp
- Lock expiration timestamp
- Last claim timestamp
- Total claimed $SCRAP
- Builder points accumulated
- PDA bumps

## Events

The program emits events for all major actions:
- `GlobalInitialized`: When the program is initialized
- `Staked`: When an NFT is staked
- `Claimed`: When rewards are claimed
- `Unstaked`: When an NFT is unstaked
- `ParamsUpdated`: When admin updates parameters

## Error Codes

- `Unauthorized`: Caller is not authorized
- `InvalidNftAmount`: NFT amount must be exactly 1
- `TooSoonToClaim`: Not enough time has passed since last claim
- `InvalidTimeRange`: Invalid timestamp range
- `MathOverflow`: Arithmetic overflow occurred
- `HardCapReached`: Total supply has reached the hard cap
- `StillLocked`: Cannot unstake before lock period expires
- `BadCollectionKey`: Invalid collection mint key
- `MetadataMintMismatch`: Metadata doesn't match NFT mint
- `NoCollection`: NFT has no collection
- `CollectionNotVerified`: Collection is not verified
- `WrongCollection`: NFT doesn't belong to the correct collection

## Technical Details

- **Framework**: Anchor (Solana)
- **Token Standard**: SPL Token
- **NFT Standard**: Metaplex Token Metadata
- **Escrow Mechanism**: PDA-controlled Associated Token Accounts
- **Mint Authority**: PDA-based mint authority for $SCRAP tokens

## Program ID

```
3Xf2nXFK5i2PLU7RCL2ZyrUKBgx1LcLWGLMVfPum8eSK
```

