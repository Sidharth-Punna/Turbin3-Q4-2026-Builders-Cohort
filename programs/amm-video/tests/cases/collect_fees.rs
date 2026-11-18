use crate::*;

/// Swap 10 X for Y and 10 Y for X, leaving 0.01 of each in the treasury.
fn swap_both_ways(env: &mut Env) {
    let trader = env.user();
    for is_x in [true, false] {
        let ix = swap_ix(&env.pool, &trader.pubkey(), is_x, 10_000_000, 0);
        env.send(&[ix], &trader).unwrap();
    }
}

#[test]
fn authority_collects_the_treasury() {
    let (mut env, _lp) = Env::with_liquidity();
    swap_both_ways(&mut env);
    assert_eq!(env.balance(&env.pool.treasury_x), 10_000);
    assert_eq!(env.balance(&env.pool.treasury_y), 10_000);

    // The admin has no X or Y accounts yet, so collecting creates them.
    let admin = env.admin.pubkey();
    let (mint_x, mint_y) = (env.pool.mint_x, env.pool.mint_y);
    assert!(!env.exists(&ata(&admin, &mint_x)));

    env.send_as_admin(&[collect_fees_ix(&env.pool, &admin)])
        .unwrap();

    assert_eq!(env.balance_of(&admin, &mint_x), 10_000);
    assert_eq!(env.balance_of(&admin, &mint_y), 10_000);
    assert_eq!(env.balance(&env.pool.treasury_x), 0);
    assert_eq!(env.balance(&env.pool.treasury_y), 0);
}

#[test]
fn collects_when_only_one_side_has_fees() {
    let (mut env, _lp) = Env::with_liquidity();
    let trader = env.user();
    let ix = swap_ix(&env.pool, &trader.pubkey(), true, 10_000_000, 0);
    env.send(&[ix], &trader).unwrap();

    let admin = env.admin.pubkey();
    env.send_as_admin(&[collect_fees_ix(&env.pool, &admin)])
        .unwrap();

    let (mint_x, mint_y) = (env.pool.mint_x, env.pool.mint_y);
    assert_eq!(env.balance_of(&admin, &mint_x), 10_000);
    assert_eq!(env.balance_of(&admin, &mint_y), 0);
}

#[test]
fn collecting_does_not_touch_the_vaults() {
    let (mut env, _lp) = Env::with_liquidity();
    swap_both_ways(&mut env);
    let reserves = env.reserves();

    let admin = env.admin.pubkey();
    env.send_as_admin(&[collect_fees_ix(&env.pool, &admin)])
        .unwrap();
    assert_eq!(env.reserves(), reserves);
}

#[test]
fn other_wallets_cannot_collect() {
    let (mut env, lp) = Env::with_liquidity();
    swap_both_ways(&mut env);

    let ix = collect_fees_ix(&env.pool, &lp.pubkey());
    assert_error(env.send(&[ix], &lp), "InvalidAuthority");
    assert_eq!(env.balance(&env.pool.treasury_x), 10_000);
}

#[test]
fn rejects_when_the_treasury_is_empty() {
    let (mut env, _lp) = Env::with_liquidity();
    let admin = env.admin.pubkey();
    let ix = collect_fees_ix(&env.pool, &admin);
    assert_error(env.send_as_admin(&[ix]), "NoFeesToCollect");
}
