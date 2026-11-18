use {crate::*, litesvm_token::Transfer};

#[test]
fn returns_a_proportional_share() {
    let (mut env, lp) = Env::with_liquidity();
    // Burning half the LP returns half of each reserve.
    let ix = withdraw_ix(&env.pool, &lp.pubkey(), LIQ_LP / 2, LIQ_X / 2, LIQ_Y / 2);
    env.send(&[ix], &lp).unwrap();

    let (mint_x, mint_y, mint_lp) = (env.pool.mint_x, env.pool.mint_y, env.pool.mint_lp);
    assert_eq!(
        env.balance_of(&lp.pubkey(), &mint_x),
        START_BALANCE - LIQ_X / 2
    );
    assert_eq!(
        env.balance_of(&lp.pubkey(), &mint_y),
        START_BALANCE - LIQ_Y / 2
    );
    assert_eq!(env.balance_of(&lp.pubkey(), &mint_lp), LIQ_LP / 2);
    assert_eq!(env.lp_supply(), LIQ_LP / 2);
    assert_eq!(env.reserves(), (LIQ_X / 2, LIQ_Y / 2));
}

#[test]
fn withdrawing_all_lp_empties_the_pool() {
    let (mut env, lp) = Env::with_liquidity();
    let ix = withdraw_ix(&env.pool, &lp.pubkey(), LIQ_LP, LIQ_X, LIQ_Y);
    env.send(&[ix], &lp).unwrap();

    let (mint_x, mint_y) = (env.pool.mint_x, env.pool.mint_y);
    assert_eq!(env.reserves(), (0, 0));
    assert_eq!(env.lp_supply(), 0);
    assert_eq!(env.balance_of(&lp.pubkey(), &mint_x), START_BALANCE);
    assert_eq!(env.balance_of(&lp.pubkey(), &mint_y), START_BALANCE);

    // The next deposit counts as a first deposit again and can set a new price.
    let ix = deposit_ix(&env.pool, &lp.pubkey(), 50_000_000, 50_000_000, 150_000_000);
    env.send(&[ix], &lp).unwrap();
    assert_eq!(env.reserves(), (50_000_000, 150_000_000));
}

#[test]
fn liquidity_providers_keep_the_lp_fee() {
    let (mut env, lp) = Env::with_liquidity();
    let trader = env.user();
    let ix = swap_ix(&env.pool, &trader.pubkey(), true, 10_000_000, 0);
    env.send(&[ix], &trader).unwrap();

    let ix = withdraw_ix(&env.pool, &lp.pubkey(), LIQ_LP, 0, 0);
    env.send(&[ix], &lp).unwrap();

    let (mint_x, mint_y) = (env.pool.mint_x, env.pool.mint_y);
    let x_back = env.balance_of(&lp.pubkey(), &mint_x) - (START_BALANCE - LIQ_X);
    let y_back = env.balance_of(&lp.pubkey(), &mint_y) - (START_BALANCE - LIQ_Y);
    // The LP gets the trader's 10 X minus the 0.01 X protocol fee, and loses
    // 18.115678 Y. With no fee the trader would have taken 18.181818 Y.
    assert_eq!(x_back, LIQ_X + 9_990_000);
    assert_eq!(y_back, LIQ_Y - 18_115_678);
    assert!((x_back as u128) * (y_back as u128) > (LIQ_X as u128) * (LIQ_Y as u128));
}

#[test]
fn creates_missing_token_accounts() {
    let (mut env, lp) = Env::with_liquidity();
    // Give LP tokens to a wallet that has never held X or Y.
    let friend = env.wallet();
    let mint_lp = env.pool.mint_lp;
    let friend_lp = env.create_token_account(&friend.pubkey(), &mint_lp);
    Transfer::new(&mut env.svm, &lp, &mint_lp, &friend_lp, 10_000_000)
        .send()
        .unwrap();

    let ix = withdraw_ix(&env.pool, &friend.pubkey(), 10_000_000, 0, 0);
    env.send(&[ix], &friend).unwrap();

    let (mint_x, mint_y) = (env.pool.mint_x, env.pool.mint_y);
    assert_eq!(env.balance_of(&friend.pubkey(), &mint_x), LIQ_X / 10);
    assert_eq!(env.balance_of(&friend.pubkey(), &mint_y), LIQ_Y / 10);
}

#[test]
fn rejects_when_min_amounts_are_too_high() {
    let (mut env, lp) = Env::with_liquidity();
    let ix = withdraw_ix(&env.pool, &lp.pubkey(), LIQ_LP / 2, LIQ_X / 2 + 1, 0);
    assert_error(env.send(&[ix], &lp), "SlippageExceeded");
}

#[test]
fn rejects_more_lp_than_the_user_holds() {
    let (mut env, lp) = Env::with_liquidity();
    let ix = withdraw_ix(&env.pool, &lp.pubkey(), LIQ_LP + 1, 0, 0);
    assert_error(env.send(&[ix], &lp), "InsufficientBalance");
}

#[test]
fn rejects_zero_amount() {
    let (mut env, lp) = Env::with_liquidity();
    let ix = withdraw_ix(&env.pool, &lp.pubkey(), 0, 0, 0);
    assert_error(env.send(&[ix], &lp), "InvalidAmount");
}
