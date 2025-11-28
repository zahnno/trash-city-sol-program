use anchor_lang::prelude::*;
use anchor_spl::{
    associated_token::AssociatedToken,
    token::{self, Mint, MintTo, Token, TokenAccount, Transfer},
};
use mpl_token_metadata::accounts::Metadata;
use std::str::FromStr;

// Seconds
pub const SECS_PER_DAY: i64 = 86_400;
pub const SECS_PER_WEEK: i64 = 604_800;

// Construction Era cap: 150M SCRAP (15% of 1B), 9 decimals => 150M * 10^9
pub const HARD_CAP_BASE_UNITS: u64 = 150_000_000u64 * 1_000_000_000u64;

// Your devnet SCRAP mint:
pub const SCRAP_MINT_STR: &str = "HvAFEMnHcnPUPu6zsGuKuCUaUoZxVeifSkRyHadeRDFi";

// TODO: Put Gorbagio VERIFIED collection mint here (Metaplex verified collection):
// If you don't want to verify yet, set REQUIRE_COLLECTION_VERIFY = false.
pub const GORBAGIO_COLLECTION_MINT_STR: &str = "B3qkk8psvGWhxuY9aZiVRVDhjoLjVi93Ki3he1xufQ8W";
pub const REQUIRE_COLLECTION_VERIFY: bool = false; // set true when you know the collection mint

declare_id!("2y4ofzgmjDaG2U5LbGpkKBzhpTYREHBGpa5oeYoNX1L2");

#[program]
pub mod trash_city_staking {
    use super::*;

    /// Initialize global config for Construction Era
    pub fn initialize_global(
        ctx: Context<InitializeGlobal>,
        params: GlobalParams,
        mint_auth_bump: u8,
    ) -> Result<()> {
        let g = &mut ctx.accounts.global;
        let now = Clock::get()?.unix_timestamp;

        g.admin = ctx.accounts.admin.key();
        g.scrap_mint = ctx.accounts.scrap_mint.key();
        g.treasury = ctx.accounts.treasury.key();

        g.start_time = now;
        g.base_rate_r0 = params.base_rate_r0;       // base units per NFT per day (no decay)
        g.min_claim_secs = params.min_claim_secs;   // e.g., 86_400
        g.treasury_skim_bp = params.treasury_skim_bp; // e.g., 200=2%

        g.hard_cap = HARD_CAP_BASE_UNITS; // 150M cap for Construction Era
        g.total_minted = 0;

        g.bump = ctx.bumps.global;
        g.mint_auth_bump = mint_auth_bump;

        emit!(GlobalInitialized {
            admin: g.admin,
            scrap_mint: g.scrap_mint,
            treasury: g.treasury,
            start_time: g.start_time,
            base_rate_r0: g.base_rate_r0,
            min_claim_secs: g.min_claim_secs,
            treasury_skim_bp: g.treasury_skim_bp,
            hard_cap: g.hard_cap,
        });

        Ok(())
    }

    /// Stake 1 Gorbagio NFT into escrow with chosen lock term.
    /// No early unstake: NFT is locked until locked_until.
    pub fn stake(ctx: Context<Stake>, lock_type: LockType) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;

        // Optional verified collection check
        if REQUIRE_COLLECTION_VERIFY {
            verify_gorbagio_collection(
                &ctx.accounts.nft_mint.key(),
                &ctx.accounts.nft_metadata,
                &gorb_collection_key()?,
            )?;
        }

        // Ensure user has exactly 1 token of this mint
        require!(
            ctx.accounts.user_nft_ata.amount == 1,
            ErrorCode::InvalidNftAmount
        );

        let stake_acc = &mut ctx.accounts.stake_account;
        stake_acc.owner = ctx.accounts.owner.key();
        stake_acc.nft_mint = ctx.accounts.nft_mint.key();
        stake_acc.lock_type = lock_type;
        stake_acc.staked_at = now;
        stake_acc.last_claim_at = now;
        stake_acc.claimed_scrap = 0;

        let lock_secs = match lock_type {
            LockType::OneDay => SECS_PER_DAY,
            LockType::OneWeek => SECS_PER_WEEK,
            LockType::OneMonth => 30 * SECS_PER_DAY,
        };
        stake_acc.locked_until = now + lock_secs;

        stake_acc.bump = ctx.bumps.stake_account;
        stake_acc.vault_bump = ctx.bumps.vault_authority;

        // Transfer NFT into escrow vault
        let cpi_accounts = Transfer {
            from: ctx.accounts.user_nft_ata.to_account_info(),
            to: ctx.accounts.vault_nft_ata.to_account_info(),
            authority: ctx.accounts.owner.to_account_info(),
        };
        let cpi_ctx =
            CpiContext::new(ctx.accounts.token_program.to_account_info(), cpi_accounts);
        token::transfer(cpi_ctx, 1)?;

        emit!(Staked {
            owner: stake_acc.owner,
            nft_mint: stake_acc.nft_mint,
            lock_type: lock_type as u8,
            staked_at: stake_acc.staked_at,
            locked_until: stake_acc.locked_until,
        });

        Ok(())
    }

    /// Claim accrued $SCRAP rewards (can claim during lock, after min_claim_secs).
    pub fn claim(ctx: Context<Claim>) -> Result<()> {
        let g = &mut ctx.accounts.global;
        let stake_acc = &mut ctx.accounts.stake_account;
        let now = Clock::get()?.unix_timestamp;

        require!(
            stake_acc.owner == ctx.accounts.owner.key(),
            ErrorCode::Unauthorized
        );

        let since_last = now - stake_acc.last_claim_at;
        require!(
            since_last >= g.min_claim_secs,
            ErrorCode::TooSoonToClaim
        );

        let base_reward = compute_reward(g, stake_acc, stake_acc.last_claim_at, now)?;
        let (user_reward, treasury_reward) = split_treasury(g, base_reward);

        // Hard cap enforcement for Construction Era (150M)
        mint_with_cap(g, user_reward + treasury_reward)?;

        // Mint to user
        mint_scrap_to(
            user_reward,
            g,
            &ctx.accounts.scrap_mint,
            &ctx.accounts.user_scrap_ata,
            &ctx.accounts.mint_authority,
            &ctx.accounts.token_program,
        )?;

        // Mint to treasury
        if treasury_reward > 0 {
            mint_scrap_to(
                treasury_reward,
                g,
                &ctx.accounts.scrap_mint,
                &ctx.accounts.treasury_scrap_ata,
                &ctx.accounts.mint_authority,
                &ctx.accounts.token_program,
            )?;
        }

        // Update stake stats
        stake_acc.claimed_scrap = stake_acc
            .claimed_scrap
            .checked_add(user_reward)
            .ok_or(ErrorCode::MathOverflow)?;
        stake_acc.last_claim_at = now;

        emit!(Claimed {
            owner: stake_acc.owner,
            nft_mint: stake_acc.nft_mint,
            amount_user: user_reward,
            amount_treasury: treasury_reward,
            total_minted: g.total_minted,
        });

        Ok(())
    }

    /// Unstake only after lock completes (no early unstake).
    /// Applies completion bonus on final rewards.
    pub fn unstake(ctx: Context<Unstake>) -> Result<()> {
        let g = &mut ctx.accounts.global;
        let stake_acc = &mut ctx.accounts.stake_account;
        let now = Clock::get()?.unix_timestamp;

        require!(
            stake_acc.owner == ctx.accounts.owner.key(),
            ErrorCode::Unauthorized
        );

        // Hard lock: must be fully matured
        require!(now >= stake_acc.locked_until, ErrorCode::StillLocked);

        // Reward since last claim to now
        let base_reward = compute_reward(g, stake_acc, stake_acc.last_claim_at, now)?;

        // Completion bonus based on lock term
        let bonus_bp = completion_bonus_bp(stake_acc.lock_type);
        let completion_bonus = (base_reward as u128)
            .checked_mul(bonus_bp as u128)
            .unwrap()
            / 10_000u128;
        let total_reward = base_reward
            .checked_add(completion_bonus as u64)
            .ok_or(ErrorCode::MathOverflow)?;

        let (user_reward, treasury_reward) = split_treasury(g, total_reward);

        mint_with_cap(g, user_reward + treasury_reward)?;

        mint_scrap_to(
            user_reward,
            g,
            &ctx.accounts.scrap_mint,
            &ctx.accounts.user_scrap_ata,
            &ctx.accounts.mint_authority,
            &ctx.accounts.token_program,
        )?;
        if treasury_reward > 0 {
            mint_scrap_to(
                treasury_reward,
                g,
                &ctx.accounts.scrap_mint,
                &ctx.accounts.treasury_scrap_ata,
                &ctx.accounts.mint_authority,
                &ctx.accounts.token_program,
            )?;
        }

        emit!(Unstaked {
            owner: stake_acc.owner,
            nft_mint: stake_acc.nft_mint,
            base_reward,
            completion_bonus: completion_bonus as u64,
            amount_user: user_reward,
            amount_treasury: treasury_reward,
            total_minted: g.total_minted,
        });

        // Return NFT and close stake account
        return_nft_and_close(ctx)
    }

    pub fn admin_set_params(ctx: Context<AdminSetParams>, params: GlobalParams) -> Result<()> {
        let g = &mut ctx.accounts.global;
        require!(
            ctx.accounts.admin.key() == g.admin,
            ErrorCode::Unauthorized
        );

        g.base_rate_r0 = params.base_rate_r0;
        g.min_claim_secs = params.min_claim_secs;
        g.treasury_skim_bp = params.treasury_skim_bp;

        emit!(ParamsUpdated {
            base_rate_r0: g.base_rate_r0,
            min_claim_secs: g.min_claim_secs,
            treasury_skim_bp: g.treasury_skim_bp,
        });

        Ok(())
    }
}

// ---------------------------
// Accounts
// ---------------------------

#[derive(Accounts)]
pub struct InitializeGlobal<'info> {
    #[account(
        init,
        payer = admin,
        seeds = [b"global"],
        bump,
        space = 8 + GlobalState::SIZE
    )]
    pub global: Account<'info, GlobalState>,

    #[account(mut)]
    pub admin: Signer<'info>,

    pub scrap_mint: Account<'info, Mint>,

    /// CHECK: treasury system account (can be any wallet for now)
    pub treasury: UncheckedAccount<'info>,

    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Stake<'info> {
    #[account(mut, seeds = [b"global"], bump = global.bump)]
    pub global: Account<'info, GlobalState>,

    #[account(mut)]
    pub owner: Signer<'info>,

    pub nft_mint: Account<'info, Mint>,

    /// User ATA holding the NFT
    #[account(
        mut,
        constraint = user_nft_ata.mint == nft_mint.key(),
        constraint = user_nft_ata.owner == owner.key()
    )]
    pub user_nft_ata: Account<'info, TokenAccount>,

    /// PDA authority for vault
    /// CHECK: PDA signer seeds in CPI
    #[account(seeds = [b"vault_auth", nft_mint.key().as_ref()], bump)]
    pub vault_authority: UncheckedAccount<'info>,

    /// Vault ATA holding the NFT
    #[account(
        init_if_needed,
        payer = owner,
        associated_token::mint = nft_mint,
        associated_token::authority = vault_authority
    )]
    pub vault_nft_ata: Account<'info, TokenAccount>,

    #[account(
        init,
        payer = owner,
        seeds = [b"stake", owner.key().as_ref(), nft_mint.key().as_ref()],
        bump,
        space = 8 + StakeAccount::SIZE
    )]
    pub stake_account: Account<'info, StakeAccount>,

    /// CHECK: Metaplex metadata PDA passed by client
    pub nft_metadata: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
    pub rent: Sysvar<'info, Rent>,
}

#[derive(Accounts)]
pub struct Claim<'info> {
    #[account(mut, seeds = [b"global"], bump = global.bump)]
    pub global: Account<'info, GlobalState>,

    #[account(mut)]
    pub owner: Signer<'info>,

    #[account(
        mut,
        seeds = [b"stake", owner.key().as_ref(), stake_account.nft_mint.as_ref()],
        bump = stake_account.bump,
        has_one = owner
    )]
    pub stake_account: Account<'info, StakeAccount>,

    #[account(mut, address = Pubkey::from_str(SCRAP_MINT_STR).unwrap())]
    pub scrap_mint: Account<'info, Mint>,

    #[account(
        mut,
        associated_token::mint = scrap_mint,
        associated_token::authority = owner
    )]
    pub user_scrap_ata: Account<'info, TokenAccount>,

    #[account(
        mut,
        associated_token::mint = scrap_mint,
        associated_token::authority = global.treasury
    )]
    pub treasury_scrap_ata: Account<'info, TokenAccount>,

    /// PDA mint authority
    /// CHECK: PDA signer
    #[account(seeds = [b"mint_auth"], bump = global.mint_auth_bump)]
    pub mint_authority: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct Unstake<'info> {
    #[account(mut, seeds = [b"global"], bump = global.bump)]
    pub global: Account<'info, GlobalState>,

    #[account(mut)]
    pub owner: Signer<'info>,

    pub nft_mint: Account<'info, Mint>,

    /// User ATA to receive NFT back
    #[account(
        mut,
        constraint = user_nft_ata.mint == nft_mint.key(),
        constraint = user_nft_ata.owner == owner.key()
    )]
    pub user_nft_ata: Account<'info, TokenAccount>,

    /// PDA authority for vault
    /// CHECK: PDA signer seeds in CPI
    #[account(seeds = [b"vault_auth", nft_mint.key().as_ref()], bump = stake_account.vault_bump)]
    pub vault_authority: UncheckedAccount<'info>,

    /// Vault ATA holding the NFT
    #[account(
        mut,
        associated_token::mint = nft_mint,
        associated_token::authority = vault_authority
    )]
    pub vault_nft_ata: Account<'info, TokenAccount>,

    #[account(
        mut,
        seeds = [b"stake", owner.key().as_ref(), nft_mint.key().as_ref()],
        bump = stake_account.bump,
        close = owner,
        has_one = owner,
        constraint = stake_account.nft_mint == nft_mint.key(),
    )]
    pub stake_account: Account<'info, StakeAccount>,

    #[account(mut, address = Pubkey::from_str(SCRAP_MINT_STR).unwrap())]
    pub scrap_mint: Account<'info, Mint>,

    #[account(
        mut,
        associated_token::mint = scrap_mint,
        associated_token::authority = owner
    )]
    pub user_scrap_ata: Account<'info, TokenAccount>,

    #[account(
        mut,
        associated_token::mint = scrap_mint,
        associated_token::authority = global.treasury
    )]
    pub treasury_scrap_ata: Account<'info, TokenAccount>,

    /// PDA mint authority
    /// CHECK: PDA signer
    #[account(seeds = [b"mint_auth"], bump = global.mint_auth_bump)]
    pub mint_authority: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct AdminSetParams<'info> {
    #[account(mut, seeds = [b"global"], bump = global.bump)]
    pub global: Account<'info, GlobalState>,
    pub admin: Signer<'info>,
}

// ---------------------------
// State
// ---------------------------

#[account]
pub struct GlobalState {
    pub admin: Pubkey,
    pub scrap_mint: Pubkey,
    pub treasury: Pubkey,

    pub start_time: i64,
    pub base_rate_r0: u64,    // base units per NFT per day (no decay)
    pub min_claim_secs: i64,  // min seconds between claims
    pub treasury_skim_bp: u16,

    pub total_minted: u64,
    pub hard_cap: u64,

    pub bump: u8,
    pub mint_auth_bump: u8,
}

impl GlobalState {
    pub const SIZE: usize =
        32 + 32 + 32 +
        8 + 8 + 8 + 2 +
        8 + 8 +
        1 + 1;
}

#[account]
pub struct StakeAccount {
    pub owner: Pubkey,
    pub nft_mint: Pubkey,
    pub lock_type: LockType,

    pub staked_at: i64,
    pub locked_until: i64,
    pub last_claim_at: i64,

    pub claimed_scrap: u64,

    pub bump: u8,
    pub vault_bump: u8,
}

impl StakeAccount {
    pub const SIZE: usize =
        32 + 32 + 1 +
        8 + 8 + 8 +
        8 +
        1 + 1;
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, PartialEq, Eq)]
pub enum LockType {
    OneDay = 0,
    OneWeek = 1,
    OneMonth = 2,
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone)]
pub struct GlobalParams {
    pub base_rate_r0: u64,     // e.g. 617_000_000_000 (617 SCRAP/day in 9 decimals)
    pub min_claim_secs: i64,   // e.g. 86_400
    pub treasury_skim_bp: u16, // e.g. 200 = 2%
}

// ---------------------------
// Reward math + helpers
// ---------------------------

fn compute_reward(
    g: &GlobalState,
    s: &StakeAccount,
    from_ts: i64,
    to_ts: i64,
) -> Result<u64> {
    require!(to_ts >= from_ts, ErrorCode::InvalidTimeRange);

    let delta_secs = (to_ts - from_ts) as u128;

    let mult_bp = term_multiplier_bp(s.lock_type);
    let effective_rate_per_day = (g.base_rate_r0 as u128)
        .checked_mul(mult_bp as u128)
        .unwrap()
        / 10_000u128;

    let reward = effective_rate_per_day
        .checked_mul(delta_secs)
        .unwrap()
        / (SECS_PER_DAY as u128);

    Ok(reward as u64)
}

fn term_multiplier_bp(lock_type: LockType) -> u16 {
    match lock_type {
        LockType::OneDay => 10_000,   // 1.0x
        LockType::OneWeek => 14_000,  // 1.4x
        LockType::OneMonth => 20_000, // 2.0x
    }
}

fn completion_bonus_bp(lock_type: LockType) -> u16 {
    match lock_type {
        LockType::OneDay => 0,
        LockType::OneWeek => 1_000,   // 10%
        LockType::OneMonth => 2_500,  // 25%
    }
}

fn treasury_skim(g: &GlobalState, amount: u64) -> u64 {
    (amount as u128 * g.treasury_skim_bp as u128 / 10_000u128) as u64
}

fn split_treasury(g: &GlobalState, amount: u64) -> (u64, u64) {
    let skim = treasury_skim(g, amount);
    (amount.saturating_sub(skim), skim)
}

fn mint_with_cap(g: &mut GlobalState, amount: u64) -> Result<()> {
    let new_total = g
        .total_minted
        .checked_add(amount)
        .ok_or(ErrorCode::MathOverflow)?;
    require!(new_total <= g.hard_cap, ErrorCode::HardCapReached);
    g.total_minted = new_total;
    Ok(())
}

fn mint_scrap_to<'info>(
    amount: u64,
    g: &GlobalState,
    scrap_mint: &Account<'info, Mint>,
    to_ata: &Account<'info, TokenAccount>,
    mint_authority: &UncheckedAccount<'info>,
    token_program: &Program<'info, Token>,
) -> Result<()> {
    if amount == 0 {
        return Ok(());
    }

    let seeds = &[b"mint_auth".as_ref(), &[g.mint_auth_bump]];
    let signer = &[&seeds[..]];

    let cpi_accounts = MintTo {
        mint: scrap_mint.to_account_info(),
        to: to_ata.to_account_info(),
        authority: mint_authority.to_account_info(),
    };
    let cpi_ctx =
        CpiContext::new_with_signer(token_program.to_account_info(), cpi_accounts, signer);
    token::mint_to(cpi_ctx, amount)?;
    Ok(())
}

fn return_nft_and_close(ctx: Context<Unstake>) -> Result<()> {
    let s = &ctx.accounts.stake_account;

    let nft_mint_key = ctx.accounts.nft_mint.key();
    let seeds = &[
        b"vault_auth".as_ref(),
        nft_mint_key.as_ref(),
        &[s.vault_bump],
    ];
    let signer = &[&seeds[..]];

    let cpi_accounts = Transfer {
        from: ctx.accounts.vault_nft_ata.to_account_info(),
        to: ctx.accounts.user_nft_ata.to_account_info(),
        authority: ctx.accounts.vault_authority.to_account_info(),
    };
    let cpi_ctx = CpiContext::new_with_signer(
        ctx.accounts.token_program.to_account_info(),
        cpi_accounts,
        signer,
    );
    token::transfer(cpi_ctx, 1)?;
    Ok(())
}

// ---------------------------
// Metaplex collection check (optional)
// ---------------------------

fn gorb_collection_key() -> Result<Pubkey> {
    Pubkey::from_str(GORBAGIO_COLLECTION_MINT_STR)
        .map_err(|_| error!(ErrorCode::BadCollectionKey))
}

fn verify_gorbagio_collection(
    nft_mint: &Pubkey,
    metadata_ai: &UncheckedAccount,
    collection_mint: &Pubkey,
) -> Result<()> {
    let md = Metadata::safe_deserialize(&metadata_ai.data.borrow())?;

    require!(md.mint == *nft_mint, ErrorCode::MetadataMintMismatch);

    let col = md.collection.ok_or(ErrorCode::NoCollection)?;
    require!(col.verified, ErrorCode::CollectionNotVerified);
    require!(col.key == *collection_mint, ErrorCode::WrongCollection);

    Ok(())
}

// ---------------------------
// Events
// ---------------------------

#[event]
pub struct GlobalInitialized {
    pub admin: Pubkey,
    pub scrap_mint: Pubkey,
    pub treasury: Pubkey,
    pub start_time: i64,
    pub base_rate_r0: u64,
    pub min_claim_secs: i64,
    pub treasury_skim_bp: u16,
    pub hard_cap: u64,
}

#[event]
pub struct ParamsUpdated {
    pub base_rate_r0: u64,
    pub min_claim_secs: i64,
    pub treasury_skim_bp: u16,
}

#[event]
pub struct Staked {
    pub owner: Pubkey,
    pub nft_mint: Pubkey,
    pub lock_type: u8,
    pub staked_at: i64,
    pub locked_until: i64,
}

#[event]
pub struct Claimed {
    pub owner: Pubkey,
    pub nft_mint: Pubkey,
    pub amount_user: u64,
    pub amount_treasury: u64,
    pub total_minted: u64,
}

#[event]
pub struct Unstaked {
    pub owner: Pubkey,
    pub nft_mint: Pubkey,
    pub base_reward: u64,
    pub completion_bonus: u64,
    pub amount_user: u64,
    pub amount_treasury: u64,
    pub total_minted: u64,
}

// ---------------------------
// Errors
// ---------------------------

#[error_code]
pub enum ErrorCode {
    #[msg("Unauthorized")]
    Unauthorized,
    #[msg("Invalid NFT amount; must be exactly 1 token")]
    InvalidNftAmount,
    #[msg("Too soon to claim rewards")]
    TooSoonToClaim,
    #[msg("Invalid time range")]
    InvalidTimeRange,
    #[msg("Math overflow")]
    MathOverflow,
    #[msg("Hard cap reached for Construction Era")]
    HardCapReached,
    #[msg("Stake is still locked")]
    StillLocked,
    #[msg("Bad Gorbagio collection mint key")]
    BadCollectionKey,
    #[msg("Metadata mint mismatch")]
    MetadataMintMismatch,
    #[msg("NFT has no collection")]
    NoCollection,
    #[msg("Collection not verified")]
    CollectionNotVerified,
    #[msg("Wrong verified collection")]
    WrongCollection,
}
