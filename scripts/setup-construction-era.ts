import * as fs from "fs";
import * as path from "path";
import * as anchor from "@coral-xyz/anchor";
import { PublicKey, SystemProgram } from "@solana/web3.js";

// -----------------------------
// CONFIG: customize these
// -----------------------------

// 1) Your deployed program ID (from `anchor keys list`)
const PROGRAM_ID = new PublicKey("REPLACE_WITH_YOUR_PROGRAM_ID");

// 2) Your SCRAP mint on devnet
const SCRAP_MINT = new PublicKey(
  "HvAFEMnHcnPUPu6zsGuKuCUaUoZxVeifSkRyHadeRDFi"
);

// 3) YOUR TREASURY PUBLIC KEY
// All treasury skimmed SCRAP will go here:
const TREASURY_PUBKEY = new PublicKey(
  "FZ4PwEu7bcjfH82B7i4fPWJu4qNimiDV7DBuVPKJaKKz"
);

// 4) Construction Era emission params
// base_rate_r0: 617 SCRAP/day per 1x NFT, 9 decimals => 617e9
const BASE_RATE_R0 = "617000000000"; // string because we'll wrap it into BN
const MIN_CLAIM_SECS = 86_400; // claim at most once per day
const TREASURY_SKIM_BP = 200;  // 2% to treasury

// 5) IDL path (adjust if needed)
const IDL_PATH = path.join(
  __dirname,
  "../target/idl/trash_city_staking.json"
);

// -----------------------------
// Script
// -----------------------------

async function main() {
  // Load IDL
  if (!fs.existsSync(IDL_PATH)) {
    throw new Error(
      `IDL not found at ${IDL_PATH}. Run "anchor build" first.`
    );
  }
  const idl = JSON.parse(fs.readFileSync(IDL_PATH, "utf8"));

  // Provider uses ANCHOR_WALLET + ANCHOR_PROVIDER_URL or solana config
  const provider = anchor.AnchorProvider.env();
  anchor.setProvider(provider);

  console.log("RPC:", provider.connection.rpcEndpoint);
  console.log("Admin wallet (signer):", provider.wallet.publicKey.toBase58());
  console.log("Treasury wallet:", TREASURY_PUBKEY.toBase58());

  // Load Anchor program
  const program = new anchor.Program(idl as anchor.Idl, PROGRAM_ID, provider);

  // Derive PDAs
  const [globalPda] = PublicKey.findProgramAddressSync(
    [Buffer.from("global")],
    PROGRAM_ID
  );

  const [mintAuthPda, mintAuthBump] = PublicKey.findProgramAddressSync(
    [Buffer.from("mint_auth")],
    PROGRAM_ID
  );

  console.log("Global PDA:", globalPda.toBase58());
  console.log("Mint Authority PDA:", mintAuthPda.toBase58());
  console.log("Mint Auth Bump:", mintAuthBump);

  // Build GlobalParams struct
  const params = {
    baseRateR0: new anchor.BN(BASE_RATE_R0),
    minClaimSecs: new anchor.BN(MIN_CLAIM_SECS),
    treasurySkimBp: TREASURY_SKIM_BP,
  };

  console.log("Initializing global state with params:", {
    baseRateR0: params.baseRateR0.toString(),
    minClaimSecs: params.minClaimSecs.toString(),
    treasurySkimBp: params.treasurySkimBp,
    treasury: TREASURY_PUBKEY.toBase58(),
  });

  // Send initialize_global
  const txSig = await program.methods
    .initializeGlobal(params, mintAuthBump)
    .accounts({
      global: globalPda,
      admin: provider.wallet.publicKey,
      scrapMint: SCRAP_MINT,
      treasury: TREASURY_PUBKEY,
      systemProgram: SystemProgram.programId,
    })
    .rpc();

  console.log("🚀 initialize_global transaction signature:", txSig);

  // Fetch + print global state
  const globalAccount = await program.account.globalState.fetch(globalPda);
  console.log("Global state loaded:", {
    admin: globalAccount.admin.toBase58(),
    scrapMint: globalAccount.scrapMint.toBase58(),
    treasury: globalAccount.treasury.toBase58(),
    startTime: globalAccount.startTime.toString(),
    baseRateR0: globalAccount.baseRateR0.toString(),
    minClaimSecs: globalAccount.minClaimSecs.toString(),
    treasurySkimBp: globalAccount.treasurySkimBp,
    totalMinted: globalAccount.totalMinted.toString(),
    hardCap: globalAccount.hardCap.toString(),
  });

  console.log("\n🔒 FINAL STEP");
  console.log("Run this command to give mint authority to the staking program PDA:");
  console.log(
    `spl-token authorize ${SCRAP_MINT.toBase58()} mint ${mintAuthPda.toBase58()}`
  );
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
