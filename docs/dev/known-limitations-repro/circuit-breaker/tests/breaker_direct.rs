// Direct state-machine tests of srpc::circuit_breaker::CircuitBreaker, with
// injected timestamps (allow_request_at / record_failure_at): no sleeps, no
// client wiring. Pins the HALF_OPEN probe-slot behaviour separately from the
// client's record_circuit_result filter.

use srpc::circuit_breaker::{CircuitBreaker, CircuitBreakerConfig, CircuitState};

fn cfg(fail: u32, succ: u32, timeout_ms: u32) -> CircuitBreakerConfig {
    let mut c = CircuitBreakerConfig::defaults();
    c.failure_threshold = fail;
    c.success_threshold = succ;
    c.timeout_ms = timeout_ms;
    c.enabled = true;
    c
}

fn st(cb: &CircuitBreaker) -> &'static str {
    srpc::circuit_breaker::circuit_state_to_string(cb.state())
}

// Trip at t0 (two failures) -> OPEN with last_failure_time = t0.
fn tripped(succ: u32) -> (CircuitBreaker, u64) {
    let cb = CircuitBreaker::new(cfg(2, succ, 50));
    let t0: u64 = 1_000_000_000; // 1000 s, arbitrary monotonic base
    cb.record_failure_at(t0);
    cb.record_failure_at(t0);
    assert!(cb.state() == CircuitState::OPEN);
    (cb, t0)
}

#[test]
fn d1_half_open_probe_slot_has_no_time_release() {
    let (cb, t0) = tripped(1);
    let timeout_us = 50_000u64;
    let before = cb.allow_request_at(t0 + timeout_us - 1);
    println!("D1 allow@t0+timeout-1us = {before} state={}", st(&cb));
    let probe = cb.allow_request_at(t0 + timeout_us);
    println!(
        "D1 allow@t0+timeout     = {probe} state={} probe_in_progress={}",
        st(&cb),
        cb.probe_in_progress.get()
    );
    // No record_* call: is there any time at which a second request is admitted?
    let mut admitted = 0;
    let offsets_s: [u64; 8] = [0, 1, 10, 60, 3600, 86_400, 30 * 86_400, 10 * 365 * 86_400];
    for off in offsets_s {
        let now = t0 + timeout_us + 1 + off * 1_000_000;
        let a = cb.allow_request_at(now);
        if a {
            admitted += 1;
        }
        println!("D1 no-record allow@probe+{off}s = {a} state={}", st(&cb));
    }
    // Also a dense sweep: 1000 calls spread over 100 open intervals.
    for i in 0..1000u64 {
        if cb.allow_request_at(t0 + timeout_us + i * 5_000) {
            admitted += 1;
        }
    }
    println!(
        "D1 RESULT: probe admitted={probe}, later admissions without a record call = {admitted} (of 1008), final state={}",
        st(&cb)
    );
    assert!(!before);
    assert!(probe);
    assert_eq!(admitted, 0);
    assert!(cb.state() == CircuitState::HALF_OPEN);
}

#[test]
fn d2_each_release_path() {
    let timeout_us = 50_000u64;
    // record_success with success_threshold=1 -> CLOSED
    {
        let (cb, t0) = tripped(1);
        assert!(cb.allow_request_at(t0 + timeout_us));
        cb.record_success();
        let after = cb.allow_request_at(t0 + timeout_us + 1);
        println!("D2 record_success: state={} next allow={after}", st(&cb));
        assert!(cb.state() == CircuitState::CLOSED && after);
    }
    // record_failure_at -> OPEN, re-timed, fresh probe after another interval
    {
        let (cb, t0) = tripped(1);
        let tp = t0 + timeout_us;
        assert!(cb.allow_request_at(tp));
        cb.record_failure_at(tp + 10);
        let immediately = cb.allow_request_at(tp + 11);
        let s1 = st(&cb);
        let later = cb.allow_request_at(tp + 10 + timeout_us);
        println!(
            "D2 record_failure: state after failure={s1} allow immediately={immediately}; allow after another interval={later} state={}",
            st(&cb)
        );
        assert!(!immediately && later && cb.state() == CircuitState::HALF_OPEN);
    }
    // reset -> CLOSED
    {
        let (cb, t0) = tripped(1);
        assert!(cb.allow_request_at(t0 + timeout_us));
        assert!(!cb.allow_request_at(t0 + timeout_us + 1));
        cb.reset();
        let a = cb.allow_request_at(t0 + timeout_us + 2);
        println!("D2 reset: state={} next allow={a}", st(&cb));
        assert!(cb.state() == CircuitState::CLOSED && a);
    }
    // set_config (same config) -> CLOSED
    {
        let (cb, t0) = tripped(1);
        assert!(cb.allow_request_at(t0 + timeout_us));
        assert!(!cb.allow_request_at(t0 + timeout_us + 1));
        cb.set_config(cb.config());
        let a = cb.allow_request_at(t0 + timeout_us + 2);
        println!("D2 set_config: state={} next allow={a}", st(&cb));
        assert!(cb.state() == CircuitState::CLOSED && a);
    }
}

#[test]
fn d3_success_in_half_open_releases_slot_and_admits_second_probe() {
    // success_threshold=2: one record_success (e.g. a straggler reply to a
    // request admitted while CLOSED) clears the slot without closing.
    let (cb, t0) = tripped(2);
    let tp = 1 + t0 + 50_000;
    assert!(cb.allow_request_at(tp)); // probe #1 admitted
    let blocked = cb.allow_request_at(tp + 1);
    cb.record_success(); // a success not belonging to probe #1
    let s = st(&cb);
    let sc = cb.success_count();
    let second = cb.allow_request_at(tp + 2);
    println!(
        "D3 blocked before success={blocked}; after one record_success state={s} success_count={sc}; second probe admitted={second}"
    );
    cb.record_success();
    println!("D3 after second record_success state={}", st(&cb));
    assert!(!blocked && second);
}

#[test]
fn d4_disabled_and_non_record_calls() {
    // Sanity: the state machine itself has no 'release without outcome' API;
    // the only clearing calls are record_success / record_failure / reset /
    // set_config. A HALF_OPEN breaker queried by state()/is_* stays put.
    let (cb, t0) = tripped(1);
    assert!(cb.allow_request_at(t0 + 50_000));
    let _ = (cb.state(), cb.is_open(), cb.is_closed(), cb.is_half_open(), cb.failure_count(), cb.success_count());
    let a = cb.allow_request(); // real clock: far from t0 (wrapping_sub path irrelevant: HALF_OPEN branch)
    println!("D4 real-clock allow_request() in HALF_OPEN with probe held = {a} state={}", st(&cb));
    assert!(!a);
}
