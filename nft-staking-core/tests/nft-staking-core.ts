import * as anchor from "@coral-xyz/anchor";
import { Program } from "@coral-xyz/anchor";
import { NftStakingCore } from "../target/types/nft_staking_core";
import { Keypair, PublicKey, SystemProgram, SYSVAR_CLOCK_PUBKEY } from "@solana/web3.js";
import { AssetV1, CollectionV1, deserializeAssetV1, deserializeCollectionV1, MPL_CORE_PROGRAM_ID } from "@metaplex-foundation/mpl-core";
import { ASSOCIATED_TOKEN_PROGRAM_ID, getAssociatedTokenAddressSync, TOKEN_PROGRAM_ID } from "@solana/spl-token";
import { expect } from "chai";

const SECONDS_PER_DAY = 86400;
const POINTS_PER_STAKED_NFT_PER_DAY = 10_000_000;
const FREEZE_PERIOD_IN_DAYS = 7;
const BURN_BONUS_DAYS = 100;

describe("nft-staking-core", () => {
  // Configure the client to use the local cluster.
  const provider = anchor.AnchorProvider.env();
  anchor.setProvider(provider);

  const program = anchor.workspace.nftStakingCore as Program<NftStakingCore>;
  const user = provider.wallet.publicKey;

  // Generate a keypair for the collection
  const collectionKeypair = Keypair.generate();
  const collection = collectionKeypair.publicKey;

  // Find the update authority for the collection (PDA)
  const updateAuthority = PublicKey.findProgramAddressSync(
    [Buffer.from("update_authority"), collection.toBuffer()],
    program.programId
  )[0];

  // Two NFTs: one is claimed from and unstaked, the other is burned
  const nftKeypair = Keypair.generate();
  const nft = nftKeypair.publicKey;
  const burnNftKeypair = Keypair.generate();
  const burnNft = burnNftKeypair.publicKey;

  // Find the config account (PDA)
  const config = PublicKey.findProgramAddressSync(
    [Buffer.from("config"), collection.toBuffer()],
    program.programId
  )[0];

  // Find the rewards mint account (PDA)
  const rewardsMint = PublicKey.findProgramAddressSync(
    [Buffer.from("rewards"), config.toBuffer()],
    program.programId
  )[0];

  const userRewardsAta = getAssociatedTokenAddressSync(rewardsMint, user, false, TOKEN_PROGRAM_ID, ASSOCIATED_TOKEN_PROGRAM_ID);

  // When the first NFT was staked, read back from its attributes
  let stakedAt: number;

  const rewardAccounts = (asset: PublicKey) => ({
    user,
    updateAuthority,
    config,
    rewardsMint,
    userRewardsAta,
    nft: asset,
    collection,
    mplCoreProgram: MPL_CORE_PROGRAM_ID,
    systemProgram: SystemProgram.programId,
    tokenProgram: TOKEN_PROGRAM_ID,
    associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
  });

  const stakeAccounts = (asset: PublicKey) => ({
    user,
    updateAuthority,
    config,
    nft: asset,
    collection,
    systemProgram: SystemProgram.programId,
    mplCoreProgram: MPL_CORE_PROGRAM_ID,
  });

  async function fetchAsset(address: PublicKey): Promise<AssetV1> {
    const info = await provider.connection.getAccountInfo(address);
    return deserializeAssetV1({ publicKey: address.toBase58(), data: new Uint8Array(info!.data) } as any);
  }

  async function fetchCollection(): Promise<CollectionV1> {
    const info = await provider.connection.getAccountInfo(collection);
    return deserializeCollectionV1({ publicKey: collection.toBase58(), data: new Uint8Array(info!.data) } as any);
  }

  async function totalStaked(): Promise<string | undefined> {
    return attribute((await fetchCollection()).attributes?.attributeList, "total_staked");
  }

  function attribute(list: { key: string; value: string }[] | undefined, key: string): string | undefined {
    return list?.find((a) => a.key === key)?.value;
  }

  // Raw token amount (6 decimals); small enough to be exact as a number
  async function rewardsBalance(): Promise<number> {
    const info = await provider.connection.getAccountInfo(userRewardsAta);
    if (!info) return 0;
    return Number((await provider.connection.getTokenAccountBalance(userRewardsAta)).value.amount);
  }

  const daysOfRewards = (days: number) => days * POINTS_PER_STAKED_NFT_PER_DAY;

  // The validator's unix time, which is what the program sees in Clock
  async function chainTime(): Promise<number> {
    const info = await provider.connection.getAccountInfo(SYSVAR_CLOCK_PUBKEY);
    return Number(info!.data.readBigInt64LE(32));
  }

  /**
   * Moves the validator's clock to `unixSeconds` with the surfnet_timeTravel RPC method.
   * Times are relative to the chain, not Date.now(), so the suite can run again on the same surfpool.
   */
  async function travelTo(unixSeconds: number): Promise<void> {
    const rpcResponse = await fetch(provider.connection.rpcEndpoint, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        jsonrpc: "2.0",
        id: 1,
        method: "surfnet_timeTravel",
        params: [{ absoluteTimestamp: unixSeconds * 1000 }],
      }),
    });

    const result = await rpcResponse.json() as { error?: any; result?: any };
    if (result.error) {
      throw new Error(`Time travel failed: ${JSON.stringify(result.error)}`);
    }

    await new Promise((resolve) => setTimeout(resolve, 1000));
  }

  async function expectError(tx: Promise<unknown>, code: string): Promise<void> {
    try {
      await tx;
    } catch (err) {
      if (err instanceof anchor.AnchorError) {
        expect(err.error.errorCode.code).to.equal(code);
        return;
      }
      throw err;
    }
    expect.fail(`expected the transaction to fail with ${code}`);
  }

  it("Create a collection", async () => {
    await program.methods.createCollection("Test Collection", "https://example.com/collection")
    .accountsPartial({
      payer: user,
      collection,
      updateAuthority,
      systemProgram: SystemProgram.programId,
      mplCoreProgram: MPL_CORE_PROGRAM_ID,
    })
    .signers([collectionKeypair])
    .rpc();
    expect(await totalStaked()).to.equal("0");
  });

  it("Mint two NFTs", async () => {
    for (const [keypair, name] of [[nftKeypair, "Test NFT"], [burnNftKeypair, "Test NFT to burn"]] as const) {
      await program.methods.mintNft(name, "https://example.com/nft")
      .accountsPartial({
        user,
        nft: keypair.publicKey,
        collection,
        updateAuthority,
        systemProgram: SystemProgram.programId,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
      })
      .signers([keypair])
      .rpc();
    }
  });

  it("Initialize stake config", async () => {
    await program.methods.initializeConfig(POINTS_PER_STAKED_NFT_PER_DAY, FREEZE_PERIOD_IN_DAYS)
    .accountsPartial({
      admin: user,
      collection,
      updateAuthority,
      config,
      rewardsMint,
      systemProgram: SystemProgram.programId,
      tokenProgram: TOKEN_PROGRAM_ID,
    })
    .rpc();
  });

  it("Stake an NFT", async () => {
    await program.methods.stake().accountsPartial(stakeAccounts(nft)).rpc();

    const asset = await fetchAsset(nft);
    const attributes = asset.attributes?.attributeList;
    expect(attribute(attributes, "staked")).to.equal("true");
    stakedAt = Number(attribute(attributes, "staked_at"));
    expect(attribute(attributes, "last_claimed_at")).to.equal(String(stakedAt));
    expect(asset.freezeDelegate?.frozen).to.equal(true);
    // The program's update authority PDA can burn it while it's staked
    expect(asset.burnDelegate?.authority.type).to.equal("UpdateAuthority");
    expect(await totalStaked()).to.equal("1");
  });

  it("Stake a second NFT", async () => {
    await program.methods.stake().accountsPartial(stakeAccounts(burnNft)).rpc();
    expect((await fetchAsset(burnNft)).freezeDelegate?.frozen).to.equal(true);
    expect(await totalStaked()).to.equal("2");
  });

  it("Can't stake an NFT that is already staked", async () => {
    await expectError(program.methods.stake().accountsPartial(stakeAccounts(nft)).rpc(), "AlreadyStaked");
    expect(await totalStaked()).to.equal("2");
  });

  it("Can't claim before a full day has passed", async () => {
    await expectError(program.methods.claimRewards().accountsPartial(rewardAccounts(nft)).rpc(), "NothingToClaim");
  });

  it("Can't unstake before the freeze period ends", async () => {
    await expectError(program.methods.unstake().accountsPartial(rewardAccounts(nft)).rpc(), "FreezePeriodNotElapsed");
  });

  it("Claim rewards without unstaking", async () => {
    // 8.5 days in: 8 whole days to claim, half a day left over
    await travelTo(stakedAt + 8.5 * SECONDS_PER_DAY);

    const before = await rewardsBalance();
    await program.methods.claimRewards().accountsPartial(rewardAccounts(nft)).rpc();
    const gained = (await rewardsBalance()) - before;
    expect(gained).to.equal(daysOfRewards(8));
    console.log(`      8.5 days in: claimed ${gained / 1e6} tokens (8 days)`);

    // Still staked and frozen; only the claim point moved, by whole days
    const asset = await fetchAsset(nft);
    const attributes = asset.attributes?.attributeList;
    expect(attribute(attributes, "staked")).to.equal("true");
    expect(attribute(attributes, "staked_at")).to.equal(String(stakedAt));
    expect(attribute(attributes, "last_claimed_at")).to.equal(String(stakedAt + 8 * SECONDS_PER_DAY));
    expect(asset.freezeDelegate?.frozen).to.equal(true);
    expect(await totalStaked()).to.equal("2");
  });

  it("Can't claim again until another full day has passed", async () => {
    await expectError(program.methods.claimRewards().accountsPartial(rewardAccounts(nft)).rpc(), "NothingToClaim");
  });

  it("Unstake pays only the days since the last claim", async () => {
    // 10.2 days in. Counting from the last claim (day 8) that is 2 whole days,
    // which shows the half day left over at the claim was kept
    await travelTo(stakedAt + 10.2 * SECONDS_PER_DAY);

    const before = await rewardsBalance();
    await program.methods.unstake().accountsPartial(rewardAccounts(nft)).rpc();
    const gained = (await rewardsBalance()) - before;
    expect(gained).to.equal(daysOfRewards(2));
    console.log(`      10.2 days in: unstaked for ${gained / 1e6} tokens (2 days)`);

    const asset = await fetchAsset(nft);
    const attributes = asset.attributes?.attributeList;
    expect(attribute(attributes, "staked")).to.equal("false");
    expect(attribute(attributes, "staked_at")).to.equal("0");
    expect(attribute(attributes, "last_claimed_at")).to.equal("0");
    expect(asset.freezeDelegate?.frozen).to.equal(false);
    expect(asset.burnDelegate).to.be.undefined;
    expect(await totalStaked()).to.equal("1");
  });

  it("Can't claim from an NFT that isn't staked", async () => {
    await expectError(program.methods.claimRewards().accountsPartial(rewardAccounts(nft)).rpc(), "NotStaked");
  });

  it("Can't burn an NFT that isn't staked", async () => {
    await expectError(program.methods.burnStakedNft().accountsPartial(rewardAccounts(nft)).rpc(), "NotStaked");
  });

  it("Burn a staked NFT for the bonus", async () => {
    // Staked about 10.2 days ago and never claimed: 10 days of rewards plus the bonus
    const before = await rewardsBalance();
    await program.methods.burnStakedNft().accountsPartial(rewardAccounts(burnNft)).rpc();
    const gained = (await rewardsBalance()) - before;
    expect(gained).to.equal(daysOfRewards(10 + BURN_BONUS_DAYS));
    console.log(`      10.2 days in: burned for ${gained / 1e6} tokens (10 days + ${BURN_BONUS_DAYS} bonus days)`);

    // Metaplex Core leaves a burned asset as one byte, Key::Uninitialized
    const info = await provider.connection.getAccountInfo(burnNft);
    expect(info!.data.length).to.equal(1);
    expect(info!.data[0]).to.equal(0);
    // It left the collection and the staked count
    const coll = await fetchCollection();
    expect(coll.numMinted).to.equal(2);
    expect(coll.currentSize).to.equal(1);
    expect(await totalStaked()).to.equal("0");
  });

  it("Stake the NFT again", async () => {
    await program.methods.stake().accountsPartial(stakeAccounts(nft)).rpc();

    const asset = await fetchAsset(nft);
    const attributes = asset.attributes?.attributeList;
    expect(attribute(attributes, "staked")).to.equal("true");
    expect(Number(attribute(attributes, "staked_at"))).to.be.greaterThan(stakedAt + 10 * SECONDS_PER_DAY);
    expect(attribute(attributes, "last_claimed_at")).to.equal(attribute(attributes, "staked_at"));
    expect(asset.freezeDelegate?.frozen).to.equal(true);
    expect(asset.burnDelegate?.authority.type).to.equal("UpdateAuthority");
    expect(await totalStaked()).to.equal("1");
  });

  it("Can't burn before the freeze period ends", async () => {
    await expectError(program.methods.burnStakedNft().accountsPartial(rewardAccounts(nft)).rpc(), "FreezePeriodNotElapsed");
  });
});
