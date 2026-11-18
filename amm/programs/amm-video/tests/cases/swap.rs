use crate::*;

#[test]
fn swap_x_for_y_charges_both_fees() {
    let (mut env, _lp) = Env::with_liquidity();
    let trader = env.user();
    // 10 X in: 0.01 X protocol fee, 0.03 X LP fee, 9.96 X moves the price.
    // Out = 200 Y * 9.96 / (100 + 9.96) = 18.115678 Y, rounded down.
    let ix = swap_ix(&env.pool, &trader.pubkey(), true, 10_000_000, 18_115_678);
    env.send(&[ix], &trader).unwrap();

    let (mint_x, mint_y) = (env.pool.mint_x, env.pool.mint_y);
    assert_eq!(
        env.balance_of(&trader.pubkey(), &mint_x),
        START_BALANCE - 10_000_000
    );
    assert_eq!(
        env.balance_of(&trader.pubkey(), &mint_y),
        START_BALANCE + 18_115_678
    );
    assert_eq!(env.balance(&env.pool.treasury_x), 10_000);
    assert_eq!(env.balance(&env.pool.treasury_y), 0);
    // The LP fee stays in the vault with the rest of the input.
    assert_eq!(env.reserves(), (LIQ_X + 9_990_000, LIQ_Y - 18_115_678));
}

#[test]
fn swap_y_for_x_charges_both_fees() {
    let (mut env, _lp) = Env::with_liquidity();
    let trader = env.user();
    // Out = 100 X * 9.96 / (200 + 9.96) = 4.743760 X, rounded down.
    let ix = swap_ix(&env.pool, &trader.pubkey(), false, 10_000_000, 4_743_760);
    env.send(&[ix], &trader).unwrap();

    let (mint_x, mint_y) = (env.pool.mint_x, env.pool.mint_y);
    assert_eq!(
        env.balance_of(&trader.pubkey(), &mint_y),
        START_BALANCE - 10_000_000
    );
    assert_eq!(
        env.balance_of(&trader.pubkey(), &mint_x),
        START_BALANCE + 4_743_760
    );
    assert_eq!(env.balance(&env.pool.treasury_y), 10_000);
    assert_eq!(env.balance(&env.pool.treasury_x), 0);
    assert_eq!(env.reserves(), (LIQ_X - 4_743_760, LIQ_Y + 9_990_000));
}

#[test]
fn zero_protocol_fee_leaves_the_treasury_empty() {
    let mut env = Env::new();
    let admin = env.admin.pubkey();
    let ix = initialize_ix(&env.pool, &admin, FEE, 0, Some(admin));
    env.send_as_admin(&[ix]).unwrap();
    let lp = env.user();
    let ix = deposit_ix(&env.pool, &lp.pubkey(), LIQ_LP, LIQ_X, LIQ_Y);
    env.send(&[ix], &lp).unwrap();

    let trader = env.user();
    // Only the LP fee: out = 200 Y * 9.97 / (100 + 9.97) = 18.132217 Y.
    let ix = swap_ix(&env.pool, &trader.pubkey(), true, 10_000_000, 18_132_217);
    env.send(&[ix], &trader).unwrap();

    assert_eq!(env.balance(&env.pool.treasury_x), 0);
    assert_eq!(env.reserves(), (LIQ_X + 10_000_000, LIQ_Y - 18_132_217));
}

#[test]
fn k_never_decreases() {
    let (mut env, _lp) = Env::with_liquidity();
    let trader = env.user();
    let mut k = (LIQ_X as u128) * (LIQ_Y as u128);

    for (is_x, amount_in) in [
        (true, 1),
        (true, 33_333),
        (false, 7_777_777),
        (true, 50_000_000),
        (false, 123_456_789),
        (false, 1_000),
    ] {
        let ix = swap_ix(&env.pool, &trader.pubkey(), is_x, amount_in, 0);
        env.send(&[ix], &trader).unwrap();

        let (x, y) = env.reserves();
        let new_k = (x as u128) * (y as u128);
        assert!(new_k >= k, "k went down after swapping {amount_in}");
        k = new_k;
    }
}

#[test]
fn creates_the_output_token_account_if_missing() {
    let (mut env, _lp) = Env::with_liquidity();
    // This trader only holds X.
    let trader = env.wallet();
    let (mint_x, mint_y) = (env.pool.mint_x, env.pool.mint_y);
    env.mint_tokens(&trader.pubkey(), &mint_x, 10_000_000);
    assert!(!env.exists(&ata(&trader.pubkey(), &mint_y)));

    let ix = swap_ix(&env.pool, &trader.pubkey(), true, 10_000_000, 0);
    env.send(&[ix], &trader).unwrap();
    assert_eq!(env.balance_of(&trader.pubkey(), &mint_y), 18_115_678);
}

#[test]
fn rejects_when_output_is_below_minimum() {
    let (mut env, _lp) = Env::with_liquidity();
    let trader = env.user();
    let ix = swap_ix(&env.pool, &trader.pubkey(), true, 10_000_000, 18_115_679);
    assert_error(env.send(&[ix], &trader), "SlippageExceeded");
}

#[test]
fn rejects_swap_that_returns_nothing() {
    let (mut env, _lp) = Env::with_liquidity();
    let trader = env.user();
    // 0.000001 Y is worth less than the smallest unit of X.
    let ix = swap_ix(&env.pool, &trader.pubkey(), false, 1, 0);
    assert_error(env.send(&[ix], &trader), "ZeroAmountOut");
}

#[test]
fn rejects_zero_amount_in() {
    let (mut env, _lp) = Env::with_liquidity();
    let trader = env.user();
    let ix = swap_ix(&env.pool, &trader.pubkey(), true, 0, 0);
    assert_error(env.send(&[ix], &trader), "InvalidAmount");
}

#[test]
fn rejects_swap_on_an_empty_pool() {
    let mut env = Env::with_pool();
    let trader = env.user();
    let ix = swap_ix(&env.pool, &trader.pubkey(), true, 10_000_000, 0);
    assert_error(env.send(&[ix], &trader), "NoLiquidityInPool");
}

#[test]
fn protocol_fee_cannot_be_redirected() {
    let (mut env, _lp) = Env::with_liquidity();
    let trader = env.user();
    // Pass an X account from the trader's second wallet where the treasury's should be.
    let second_wallet = env.wallet();
    let mint_x = env.pool.mint_x;
    let fake_treasury = env.create_token_account(&second_wallet.pubkey(), &mint_x);

    let mut ix = swap_ix(&env.pool, &trader.pubkey(), true, 10_000_000, 0);
    for meta in ix.accounts.iter_mut() {
        if meta.pubkey == env.pool.treasury_x {
            meta.pubkey = fake_treasury;
        }
    }
    assert_error(env.send(&[ix], &trader), "ConstraintTokenOwner");
}
