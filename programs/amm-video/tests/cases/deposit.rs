use crate::*;

#[test]
fn first_deposit_sets_the_price() {
    let mut env = Env::with_pool();
    let user = env.user();
    let ix = deposit_ix(&env.pool, &user.pubkey(), LIQ_LP, LIQ_X, LIQ_Y);
    env.send(&[ix], &user).unwrap();

    let (mint_x, mint_y, mint_lp) = (env.pool.mint_x, env.pool.mint_y, env.pool.mint_lp);
    assert_eq!(env.reserves(), (LIQ_X, LIQ_Y));
    assert_eq!(env.lp_supply(), LIQ_LP);
    assert_eq!(env.balance_of(&user.pubkey(), &mint_lp), LIQ_LP);
    assert_eq!(
        env.balance_of(&user.pubkey(), &mint_x),
        START_BALANCE - LIQ_X
    );
    assert_eq!(
        env.balance_of(&user.pubkey(), &mint_y),
        START_BALANCE - LIQ_Y
    );
}

#[test]
fn later_deposits_match_the_pool_ratio() {
    let (mut env, _lp) = Env::with_liquidity();
    let user = env.user();
    // 10 LP is a tenth of the pool: 10 X and 20 Y.
    let ix = deposit_ix(
        &env.pool,
        &user.pubkey(),
        10_000_000,
        10_000_000,
        20_000_000,
    );
    env.send(&[ix], &user).unwrap();

    let (mint_x, mint_y, mint_lp) = (env.pool.mint_x, env.pool.mint_y, env.pool.mint_lp);
    assert_eq!(
        env.balance_of(&user.pubkey(), &mint_x),
        START_BALANCE - 10_000_000
    );
    assert_eq!(
        env.balance_of(&user.pubkey(), &mint_y),
        START_BALANCE - 20_000_000
    );
    assert_eq!(env.balance_of(&user.pubkey(), &mint_lp), 10_000_000);
    assert_eq!(env.reserves(), (LIQ_X + 10_000_000, LIQ_Y + 20_000_000));
    assert_eq!(env.lp_supply(), LIQ_LP + 10_000_000);
}

#[test]
fn deposit_amounts_round_up_in_favour_of_the_pool() {
    let mut env = Env::with_pool();
    // 10 X and 10 Y for 3 LP, so 1 LP is worth 3.33 of each token.
    let first = env.user();
    let ix = deposit_ix(&env.pool, &first.pubkey(), 3, 10, 10);
    env.send(&[ix], &first).unwrap();

    let second = env.user();
    let ix = deposit_ix(&env.pool, &second.pubkey(), 1, 4, 4);
    env.send(&[ix], &second).unwrap();

    // The second user pays 4 of each, not 3, so the first user is not diluted.
    let (mint_x, mint_y) = (env.pool.mint_x, env.pool.mint_y);
    assert_eq!(env.balance_of(&second.pubkey(), &mint_x), START_BALANCE - 4);
    assert_eq!(env.balance_of(&second.pubkey(), &mint_y), START_BALANCE - 4);
    assert_eq!(env.reserves(), (14, 14));
}

#[test]
fn rejects_when_max_amounts_are_too_low() {
    let (mut env, _lp) = Env::with_liquidity();
    let user = env.user();
    // 10 LP needs 20 Y, but the user allows 19.999999.
    let ix = deposit_ix(
        &env.pool,
        &user.pubkey(),
        10_000_000,
        10_000_000,
        19_999_999,
    );
    assert_error(env.send(&[ix], &user), "SlippageExceeded");
}

#[test]
fn rejects_zero_lp_amount() {
    let (mut env, lp) = Env::with_liquidity();
    let ix = deposit_ix(&env.pool, &lp.pubkey(), 0, LIQ_X, LIQ_Y);
    assert_error(env.send(&[ix], &lp), "InvalidAmount");
}

#[test]
fn first_deposit_needs_both_tokens() {
    let mut env = Env::with_pool();
    let user = env.user();
    let ix = deposit_ix(&env.pool, &user.pubkey(), LIQ_LP, LIQ_X, 0);
    assert_error(env.send(&[ix], &user), "InvalidAmount");
}
