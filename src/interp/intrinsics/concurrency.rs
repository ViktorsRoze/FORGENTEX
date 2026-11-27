//! Built-in functions: deterministic concurrency: clocks, timers, tasks, wake tokens, channels, and readiness.
//!
//! Moved verbatim from the single `eval_runtime_intrinsic` match. A name this
//! file does not own falls through to `Ok(None)`, and the dispatcher asks the
//! next domain.

use super::super::*;

impl Interpreter<'_> {
    pub(in crate::interp) fn eval_concurrency_intrinsic(
        &self,
        name: &str,
        args: &[Expr],
        env: &mut HashMap<String, Value>,
    ) -> Result<Option<Value>, String> {
        match name {
            "clock_new" => {
                expect_arity(name, args, 0)?;
                let id = self.concurrency.allocate_clock();
                self.record_concurrency(
                    "clock.new",
                    &id.to_string(),
                    "open",
                    0,
                    Some(MAX_CLOCK_TIMERS),
                );
                Ok(Some(Value::AsyncClock {
                    id,
                    now: std::rc::Rc::new(std::cell::Cell::new(0)),
                    timers: std::rc::Rc::new(std::cell::RefCell::new(Vec::new())),
                }))
            }
            "clock_now" => {
                expect_arity(name, args, 1)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "clock_target",
                        "clock_now expects an async-clock variable",
                    ));
                };
                let now = match env.get(var) {
                    Some(Value::AsyncClock { now, .. }) => now.get(),
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("clock_now target '{var}' is not an async clock"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown async clock '{var}'"),
                        ));
                    }
                };
                self.record_concurrency("clock.now", var, "observed", now, None);
                Ok(Some(Value::Int(now as i64)))
            }
            "timer_after" => {
                expect_arity(name, args, 2)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "clock_target",
                        "timer_after expects an async-clock variable",
                    ));
                };
                match env.get(var) {
                    Some(Value::AsyncClock { .. }) => {}
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("timer_after target '{var}' is not an async clock"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown async clock '{var}'"),
                        ));
                    }
                }
                let delay = self.eval_expr(&args[1], env)?.as_i64()?;
                let delay = usize::try_from(delay)
                    .ok()
                    .filter(|delay| *delay <= MAX_CLOCK_TICK)
                    .ok_or_else(|| {
                        trap(
                            "timer_range",
                            format!("timer delay must be between 0 and {MAX_CLOCK_TICK}"),
                        )
                    })?;
                let (now, timers) = match env.get(var) {
                    Some(Value::AsyncClock { now, timers, .. }) => (now.get(), timers.clone()),
                    _ => unreachable!("async-clock binding changed type while evaluating delay"),
                };
                let deadline = now
                    .checked_add(delay)
                    .filter(|tick| *tick <= MAX_CLOCK_TICK)
                    .ok_or_else(|| {
                        trap(
                            "clock_range",
                            format!("timer deadline cannot exceed logical tick {MAX_CLOCK_TICK}"),
                        )
                    })?;
                let scheduled = timers.borrow().len();
                if delay > 0 && scheduled >= MAX_CLOCK_TIMERS {
                    self.record_concurrency(
                        "timer.after",
                        var,
                        "capacity_exhausted",
                        scheduled,
                        Some(MAX_CLOCK_TIMERS),
                    );
                    return Err(trap(
                        "timer_capacity",
                        format!(
                            "async clock '{var}' cannot hold more than {MAX_CLOCK_TIMERS} timers"
                        ),
                    ));
                }
                let token_id = self.concurrency.allocate_wake_token();
                let signaled = std::rc::Rc::new(std::cell::Cell::new(delay == 0));
                let cancelled = std::rc::Rc::new(std::cell::Cell::new(false));
                let waiters = std::rc::Rc::new(std::cell::Cell::new(0));
                let (decision, count) = if delay == 0 {
                    ("ready", scheduled)
                } else {
                    let count = scheduled + 1;
                    timers.borrow_mut().push(TimerRegistration {
                        deadline,
                        sequence: self.concurrency.allocate_timer_sequence(),
                        token_id,
                        signaled: signaled.clone(),
                        cancelled: cancelled.clone(),
                        waiters: waiters.clone(),
                    });
                    ("scheduled", count)
                };
                self.record_concurrency(
                    "timer.after",
                    var,
                    decision,
                    count,
                    Some(MAX_CLOCK_TIMERS),
                );
                Ok(Some(Value::WakeToken {
                    id: token_id,
                    signaled,
                    cancelled,
                    waiters,
                    timer_queue: Some(timers),
                }))
            }
            "timer_interval" => {
                expect_arity(name, args, 2)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "clock_target",
                        "timer_interval expects an async-clock variable",
                    ));
                };
                match env.get(var) {
                    Some(Value::AsyncClock { .. }) => {}
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("timer_interval target '{var}' is not an async clock"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown async clock '{var}'"),
                        ));
                    }
                }
                let period = self.eval_expr(&args[1], env)?.as_i64()?;
                let period = usize::try_from(period)
                    .ok()
                    .filter(|period| (1..=MAX_CLOCK_TICK).contains(period))
                    .ok_or_else(|| {
                        trap(
                            "timer_interval_range",
                            format!("timer interval period must be between 1 and {MAX_CLOCK_TICK}"),
                        )
                    })?;
                let (now, timers) = match env.get(var) {
                    Some(Value::AsyncClock { now, timers, .. }) => (now.clone(), timers.clone()),
                    _ => unreachable!("async-clock binding changed type while evaluating period"),
                };
                let first_deadline = now
                    .get()
                    .checked_add(period)
                    .filter(|tick| *tick <= MAX_CLOCK_TICK)
                    .ok_or_else(|| {
                        trap(
                            "clock_range",
                            format!(
                                "first interval deadline cannot exceed logical tick {MAX_CLOCK_TICK}"
                            ),
                        )
                    })?;
                let id = self.concurrency.allocate_interval();
                self.record_concurrency(
                    "timer.interval.open",
                    &id.to_string(),
                    "open",
                    period,
                    Some(MAX_CLOCK_TICK),
                );
                Ok(Some(Value::IntervalTimer {
                    id,
                    now,
                    timers,
                    period,
                    next_deadline: std::rc::Rc::new(std::cell::Cell::new(Some(first_deadline))),
                    open: std::rc::Rc::new(std::cell::Cell::new(true)),
                }))
            }
            "timer_interval_next" => {
                expect_arity(name, args, 1)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "timer_interval_target",
                        "timer_interval_next expects an interval-timer variable",
                    ));
                };
                let (id, now, timers, period, next_deadline, open) = match env.get(var) {
                    Some(Value::IntervalTimer {
                        id,
                        now,
                        timers,
                        period,
                        next_deadline,
                        open,
                    }) => (
                        *id,
                        now.clone(),
                        timers.clone(),
                        *period,
                        next_deadline.clone(),
                        open.clone(),
                    ),
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("timer_interval_next target '{var}' is not an interval timer"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown interval timer '{var}'"),
                        ));
                    }
                };
                if !open.get() {
                    return Err(trap(
                        "timer_interval_closed",
                        format!("interval timer '{var}' is closed"),
                    ));
                }
                let deadline = next_deadline.get().ok_or_else(|| {
                    trap(
                        "timer_interval_exhausted",
                        format!(
                            "interval timer '{var}' has no deadline at or below logical tick {MAX_CLOCK_TICK}"
                        ),
                    )
                })?;
                let scheduled = timers.borrow().len();
                let ready = deadline <= now.get();
                if !ready && scheduled >= MAX_CLOCK_TIMERS {
                    self.record_concurrency(
                        "timer.interval.next",
                        &id.to_string(),
                        "capacity_exhausted",
                        scheduled,
                        Some(MAX_CLOCK_TIMERS),
                    );
                    return Err(trap(
                        "timer_capacity",
                        format!(
                            "interval timer '{var}' cannot reserve more than {MAX_CLOCK_TIMERS} clock timers"
                        ),
                    ));
                }
                let token_id = self.concurrency.allocate_wake_token();
                let signaled = std::rc::Rc::new(std::cell::Cell::new(ready));
                let cancelled = std::rc::Rc::new(std::cell::Cell::new(false));
                let waiters = std::rc::Rc::new(std::cell::Cell::new(0));
                if !ready {
                    timers.borrow_mut().push(TimerRegistration {
                        deadline,
                        sequence: self.concurrency.allocate_timer_sequence(),
                        token_id,
                        signaled: signaled.clone(),
                        cancelled: cancelled.clone(),
                        waiters: waiters.clone(),
                    });
                }
                next_deadline.set(
                    deadline
                        .checked_add(period)
                        .filter(|tick| *tick <= MAX_CLOCK_TICK),
                );
                let count = timers.borrow().len();
                self.record_concurrency(
                    "timer.interval.next",
                    &id.to_string(),
                    if ready { "ready" } else { "scheduled" },
                    count,
                    Some(MAX_CLOCK_TIMERS),
                );
                Ok(Some(Value::WakeToken {
                    id: token_id,
                    signaled,
                    cancelled,
                    waiters,
                    timer_queue: Some(timers),
                }))
            }
            "timer_interval_cancel" => {
                expect_arity(name, args, 1)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "timer_interval_target",
                        "timer_interval_cancel expects an interval-timer variable",
                    ));
                };
                let (id, timers, open) = match env.get(var) {
                    Some(Value::IntervalTimer {
                        id, timers, open, ..
                    }) => (*id, timers.clone(), open.clone()),
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!(
                                "timer_interval_cancel target '{var}' is not an interval timer"
                            ),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown interval timer '{var}'"),
                        ));
                    }
                };
                let did_cancel = open.replace(false);
                self.record_concurrency(
                    "timer.interval.cancel",
                    &id.to_string(),
                    if did_cancel {
                        "closed"
                    } else {
                        "already_closed"
                    },
                    timers.borrow().len(),
                    Some(MAX_CLOCK_TIMERS),
                );
                Ok(Some(Value::Bool(did_cancel)))
            }
            "timer_cancel" => {
                expect_arity(name, args, 1)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "timer_target",
                        "timer_cancel expects a timer wake-token variable",
                    ));
                };
                let (id, signaled, cancelled, waiters, timers) = match env.get(var) {
                    Some(Value::WakeToken {
                        id,
                        signaled,
                        cancelled,
                        waiters,
                        timer_queue: Some(timers),
                    }) => (
                        *id,
                        signaled.clone(),
                        cancelled.clone(),
                        waiters.clone(),
                        timers.clone(),
                    ),
                    Some(Value::WakeToken { .. }) => {
                        return Err(trap(
                            "timer_source",
                            format!("timer_cancel target '{var}' is not a logical timer token"),
                        ));
                    }
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("timer_cancel target '{var}' is not a wake token"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown timer token '{var}'"),
                        ));
                    }
                };
                let active = timers.borrow().iter().any(|timer| timer.token_id == id);
                let (decision, did_cancel) = if signaled.get() {
                    timers.borrow_mut().retain(|timer| timer.token_id != id);
                    ("already_fired", false)
                } else if cancelled.get() {
                    timers.borrow_mut().retain(|timer| timer.token_id != id);
                    ("already_cancelled", false)
                } else if !active {
                    ("already_closed", false)
                } else {
                    if waiters.get() != 0 {
                        return Err(trap(
                            "timer_cancel_waiters",
                            format!(
                                "timer token '{var}' has {} parked waiter(s); cancel the tasks first",
                                waiters.get()
                            ),
                        ));
                    }
                    cancelled.set(true);
                    timers.borrow_mut().retain(|timer| timer.token_id != id);
                    ("cancelled", true)
                };
                let count = timers.borrow().len();
                self.record_concurrency(
                    "timer.cancel",
                    &id.to_string(),
                    decision,
                    count,
                    Some(MAX_CLOCK_TIMERS),
                );
                Ok(Some(Value::Bool(did_cancel)))
            }
            "timer_reschedule" => {
                expect_arity(name, args, 3)?;
                let Expr::Var(clock_var) = &args[0] else {
                    return Err(trap(
                        "clock_target",
                        "timer_reschedule expects an async-clock variable",
                    ));
                };
                let Expr::Var(token_var) = &args[1] else {
                    return Err(trap(
                        "timer_target",
                        "timer_reschedule expects a timer wake-token variable",
                    ));
                };
                match env.get(clock_var) {
                    Some(Value::AsyncClock { .. }) => {}
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("timer_reschedule target '{clock_var}' is not an async clock"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown async clock '{clock_var}'"),
                        ));
                    }
                }
                match env.get(token_var) {
                    Some(Value::WakeToken { .. }) => {}
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("timer_reschedule target '{token_var}' is not a wake token"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown timer token '{token_var}'"),
                        ));
                    }
                }
                let delay = self.eval_expr(&args[2], env)?.as_i64()?;
                let delay = usize::try_from(delay)
                    .ok()
                    .filter(|delay| *delay <= MAX_CLOCK_TICK)
                    .ok_or_else(|| {
                        trap(
                            "timer_range",
                            format!("timer delay must be between 0 and {MAX_CLOCK_TICK}"),
                        )
                    })?;
                let (now, clock_timers) = match env.get(clock_var) {
                    Some(Value::AsyncClock { now, timers, .. }) => (now.get(), timers.clone()),
                    _ => unreachable!("async-clock binding changed type while evaluating delay"),
                };
                let (id, signaled, cancelled, timers) = match env.get(token_var) {
                    Some(Value::WakeToken {
                        id,
                        signaled,
                        cancelled,
                        timer_queue: Some(timers),
                        ..
                    }) => (*id, signaled.clone(), cancelled.clone(), timers.clone()),
                    Some(Value::WakeToken { .. }) => {
                        return Err(trap(
                            "timer_source",
                            format!(
                                "timer_reschedule target '{token_var}' is not a logical timer token"
                            ),
                        ));
                    }
                    _ => unreachable!("timer-token binding changed type while evaluating delay"),
                };
                if !std::rc::Rc::ptr_eq(&timers, &clock_timers) {
                    return Err(trap(
                        "timer_reschedule_clock",
                        format!("timer token '{token_var}' belongs to a different async clock"),
                    ));
                }
                let deadline = now
                    .checked_add(delay)
                    .filter(|tick| *tick <= MAX_CLOCK_TICK)
                    .ok_or_else(|| {
                        trap(
                            "clock_range",
                            format!("timer deadline cannot exceed logical tick {MAX_CLOCK_TICK}"),
                        )
                    })?;
                let active = timers.borrow().iter().any(|timer| timer.token_id == id);
                if signaled.get() || cancelled.get() || !active {
                    timers.borrow_mut().retain(|timer| timer.token_id != id);
                    let decision = if signaled.get() {
                        "already_fired"
                    } else if cancelled.get() {
                        "already_cancelled"
                    } else {
                        "already_closed"
                    };
                    let count = timers.borrow().len();
                    self.record_concurrency(
                        "timer.reschedule",
                        &id.to_string(),
                        decision,
                        count,
                        Some(MAX_CLOCK_TIMERS),
                    );
                    return Ok(Some(Value::Bool(false)));
                }
                let registration = {
                    let mut scheduled = timers.borrow_mut();
                    let index = scheduled
                        .iter()
                        .position(|timer| timer.token_id == id)
                        .expect("active timer registration was observed above");
                    scheduled.remove(index)
                };
                let decision = if delay == 0 {
                    signaled.set(true);
                    "ready"
                } else {
                    timers.borrow_mut().push(TimerRegistration {
                        deadline,
                        sequence: self.concurrency.allocate_timer_sequence(),
                        token_id: id,
                        signaled: registration.signaled,
                        cancelled: registration.cancelled,
                        waiters: registration.waiters,
                    });
                    "rescheduled"
                };
                let count = timers.borrow().len();
                self.record_concurrency(
                    "timer.reschedule",
                    &id.to_string(),
                    decision,
                    count,
                    Some(MAX_CLOCK_TIMERS),
                );
                Ok(Some(Value::Bool(true)))
            }
            "clock_advance" => {
                expect_arity(name, args, 2)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "clock_target",
                        "clock_advance expects an async-clock variable",
                    ));
                };
                match env.get(var) {
                    Some(Value::AsyncClock { .. }) => {}
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("clock_advance target '{var}' is not an async clock"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown async clock '{var}'"),
                        ));
                    }
                }
                let ticks = self.eval_expr(&args[1], env)?.as_i64()?;
                let ticks = usize::try_from(ticks)
                    .ok()
                    .filter(|ticks| *ticks <= MAX_CLOCK_TICK)
                    .ok_or_else(|| {
                        trap(
                            "clock_range",
                            format!("clock advance must be between 0 and {MAX_CLOCK_TICK} ticks"),
                        )
                    })?;
                let (now, timers) = match env.get(var) {
                    Some(Value::AsyncClock { now, timers, .. }) => (now.clone(), timers.clone()),
                    _ => unreachable!("async-clock binding changed type while evaluating ticks"),
                };
                let new_now = now
                    .get()
                    .checked_add(ticks)
                    .filter(|tick| *tick <= MAX_CLOCK_TICK)
                    .ok_or_else(|| {
                        trap(
                            "clock_range",
                            format!("logical clock cannot exceed tick {MAX_CLOCK_TICK}"),
                        )
                    })?;
                now.set(new_now);
                let mut due = Vec::new();
                {
                    let mut scheduled = timers.borrow_mut();
                    let mut pending = Vec::with_capacity(scheduled.len());
                    for timer in scheduled.drain(..) {
                        if timer.deadline <= new_now {
                            due.push(timer);
                        } else {
                            pending.push(timer);
                        }
                    }
                    *scheduled = pending;
                }
                due.sort_by_key(|timer| (timer.deadline, timer.sequence));
                for timer in &due {
                    if timer.cancelled.get() {
                        continue;
                    }
                    let decision = if timer.signaled.replace(true) {
                        "already_signaled"
                    } else {
                        "signaled"
                    };
                    self.record_concurrency(
                        "timer.fire",
                        &timer.token_id.to_string(),
                        decision,
                        timer.waiters.get(),
                        Some(MAX_WAKE_TOKEN_WAITERS),
                    );
                }
                self.record_concurrency(
                    "clock.advance",
                    var,
                    "advanced",
                    due.len(),
                    Some(MAX_CLOCK_TIMERS),
                );
                Ok(Some(Value::Int(due.len() as i64)))
            }
            "wake_token_new" => {
                expect_arity(name, args, 0)?;
                let id = self.concurrency.allocate_wake_token();
                self.record_concurrency(
                    "wake_token.new",
                    &id.to_string(),
                    "open",
                    0,
                    Some(MAX_WAKE_TOKEN_WAITERS),
                );
                Ok(Some(Value::WakeToken {
                    id,
                    signaled: std::rc::Rc::new(std::cell::Cell::new(false)),
                    cancelled: std::rc::Rc::new(std::cell::Cell::new(false)),
                    waiters: std::rc::Rc::new(std::cell::Cell::new(0)),
                    timer_queue: None,
                }))
            }
            "wake_token_signal" => {
                expect_arity(name, args, 1)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "wake_token_target",
                        "wake_token_signal expects a wake-token variable",
                    ));
                };
                let (decision, awakened, waiters) = match env.get(var) {
                    Some(Value::WakeToken {
                        signaled,
                        cancelled,
                        waiters,
                        ..
                    }) => {
                        let waiters = waiters.get();
                        if cancelled.get() {
                            ("cancelled", 0, waiters)
                        } else if signaled.replace(true) {
                            ("already_signaled", 0, waiters)
                        } else {
                            ("signaled", waiters, waiters)
                        }
                    }
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("wake_token_signal target '{var}' is not a wake token"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown wake token '{var}'"),
                        ));
                    }
                };
                self.record_concurrency(
                    "wake_token.signal",
                    var,
                    decision,
                    waiters,
                    Some(MAX_WAKE_TOKEN_WAITERS),
                );
                Ok(Some(Value::Int(awakened as i64)))
            }
            "wake_token_select" => {
                expect_arity(name, args, 1)?;
                let value = self.eval_expr(&args[0], env)?;
                let Value::Array(arms) = value else {
                    return Err(trap(
                        "wake_token_select_type",
                        "wake_token_select expects a Vec[WakeToken]",
                    ));
                };
                if arms.len() > MAX_WAKE_TOKEN_SELECT_ARMS {
                    self.record_concurrency(
                        "wake_token.select",
                        "set",
                        "capacity_exhausted",
                        arms.len(),
                        Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                    );
                    return Err(trap(
                        "wake_token_select_capacity",
                        format!(
                            "wake_token_select cannot inspect more than {MAX_WAKE_TOKEN_SELECT_ARMS} arms"
                        ),
                    ));
                }
                let mut tokens = Vec::with_capacity(arms.len());
                let mut ids = BTreeSet::new();
                for arm in arms {
                    let Value::WakeToken {
                        id,
                        signaled,
                        cancelled,
                        waiters,
                        timer_queue,
                    } = arm
                    else {
                        return Err(trap(
                            "wake_token_select_type",
                            "wake_token_select expects every arm to be a WakeToken",
                        ));
                    };
                    if !ids.insert(id) {
                        return Err(trap(
                            "wake_token_select_duplicate",
                            format!("wake_token_select contains duplicate token {id}"),
                        ));
                    }
                    if cancelled.get() {
                        return Err(trap(
                            "wake_token_select_cancelled",
                            format!("wake_token_select arm {id} is already cancelled"),
                        ));
                    }
                    if waiters.get() != 0 {
                        return Err(trap(
                            "wake_token_select_waiters",
                            format!(
                                "wake_token_select arm {id} already has {} parked waiter(s)",
                                waiters.get()
                            ),
                        ));
                    }
                    tokens.push((id, signaled, cancelled, timer_queue));
                }
                let winner = tokens.iter().position(|(_, signaled, _, _)| signaled.get());
                let Some(winner) = winner else {
                    self.record_concurrency(
                        "wake_token.select",
                        "set",
                        "pending",
                        tokens.len(),
                        Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                    );
                    return Ok(Some(Value::Variant {
                        enum_name: "Option".to_string(),
                        variant: "None".to_string(),
                        value: None,
                    }));
                };
                let winner_id = tokens[winner].0;
                if let Some(queue) = &tokens[winner].3 {
                    queue
                        .borrow_mut()
                        .retain(|timer| timer.token_id != winner_id);
                }
                for (index, (id, _, cancelled, timer_queue)) in tokens.iter().enumerate() {
                    if index == winner {
                        continue;
                    }
                    cancelled.set(true);
                    if let Some(queue) = timer_queue {
                        queue.borrow_mut().retain(|timer| timer.token_id != *id);
                    }
                    self.record_concurrency(
                        "wake_token.cancel",
                        &id.to_string(),
                        "select_loser",
                        index,
                        Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                    );
                }
                self.record_concurrency(
                    "wake_token.select",
                    &winner_id.to_string(),
                    "selected",
                    winner,
                    Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                );
                Ok(Some(Value::Variant {
                    enum_name: "Option".to_string(),
                    variant: "Some".to_string(),
                    value: Some(Box::new(Value::Int(winner as i64))),
                }))
            }
            "readiness_arm_token"
            | "readiness_arm_task"
            | "readiness_arm_channel"
            | "readiness_arm_channel_send"
            | "readiness_arm_file_read"
            | "readiness_arm_file_create" => {
                expect_arity(name, args, 1)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "readiness_target",
                        format!("{name} expects a handle variable"),
                    ));
                };
                let source = match (name, env.get(var)) {
                    (
                        "readiness_arm_token",
                        Some(Value::WakeToken {
                            id,
                            signaled,
                            cancelled,
                            waiters,
                            timer_queue,
                        }),
                    ) => {
                        if cancelled.get() {
                            return Err(trap(
                                "readiness_arm_cancelled",
                                format!("wake token '{var}' is already cancelled"),
                            ));
                        }
                        if waiters.get() != 0 {
                            return Err(trap(
                                "readiness_arm_waiters",
                                format!(
                                    "wake token '{var}' already has {} parked waiter(s); adapt the task instead",
                                    waiters.get()
                                ),
                            ));
                        }
                        ReadinessSource::Token {
                            target: format!("token:{var}"),
                            id: *id,
                            signaled: signaled.clone(),
                            cancelled: cancelled.clone(),
                            waiters: waiters.clone(),
                            timer_queue: timer_queue.clone(),
                        }
                    }
                    (
                        "readiness_arm_task",
                        Some(Value::Task {
                            state, ready, open, ..
                        }),
                    ) => {
                        if !open.get() {
                            return Err(trap(
                                "readiness_arm_closed",
                                format!("task '{var}' is already closed"),
                            ));
                        }
                        ReadinessSource::Task {
                            target: format!("task:{var}"),
                            ready: ready.clone(),
                            open: open.clone(),
                            waiting: match state {
                                TaskState::Waiting(registration) => Some(registration.clone()),
                                _ => None,
                            },
                        }
                    }
                    ("readiness_arm_channel", Some(Value::Channel { readable, .. })) => {
                        ReadinessSource::Channel {
                            target: format!("channel:{var}"),
                            readable: readable.clone(),
                        }
                    }
                    ("readiness_arm_channel_send", Some(Value::Channel { writable, .. })) => {
                        ReadinessSource::ChannelSend {
                            target: format!("channel_send:{var}"),
                            writable: writable.clone(),
                        }
                    }
                    ("readiness_arm_file_read", Some(Value::String(path))) => {
                        let resolved = self.require_io()?.resolve_file_readiness(path)?;
                        ReadinessSource::FileRead {
                            target: format!("file_read:{var}"),
                            path: resolved,
                        }
                    }
                    ("readiness_arm_file_create", Some(Value::String(path))) => {
                        let resolved = self.require_io()?.resolve_file_create_readiness(path)?;
                        ReadinessSource::FileCreate {
                            target: format!("file_create:{var}"),
                            path: resolved,
                        }
                    }
                    ("readiness_arm_token", Some(_)) => {
                        return Err(trap(
                            "type_error",
                            format!("readiness_arm_token target '{var}' is not a wake token"),
                        ));
                    }
                    ("readiness_arm_task", Some(_)) => {
                        return Err(trap(
                            "type_error",
                            format!("readiness_arm_task target '{var}' is not a task"),
                        ));
                    }
                    ("readiness_arm_channel", Some(_)) => {
                        return Err(trap(
                            "type_error",
                            format!("readiness_arm_channel target '{var}' is not a channel"),
                        ));
                    }
                    ("readiness_arm_channel_send", Some(_)) => {
                        return Err(trap(
                            "type_error",
                            format!("readiness_arm_channel_send target '{var}' is not a channel"),
                        ));
                    }
                    ("readiness_arm_file_read", Some(_)) => {
                        return Err(trap(
                            "type_error",
                            format!("readiness_arm_file_read target '{var}' is not a Path"),
                        ));
                    }
                    ("readiness_arm_file_create", Some(_)) => {
                        return Err(trap(
                            "type_error",
                            format!("readiness_arm_file_create target '{var}' is not a Path"),
                        ));
                    }
                    (_, None) => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown readiness source '{var}'"),
                        ));
                    }
                    _ => unreachable!("readiness adapter name was matched above"),
                };
                self.record_concurrency(
                    "readiness.arm",
                    readiness_source_target(&source),
                    if readiness_source_is_ready(&source) {
                        "ready"
                    } else {
                        "pending"
                    },
                    usize::from(readiness_source_is_ready(&source)),
                    None,
                );
                Ok(Some(Value::ReadinessArm { source }))
            }
            "readiness_wait" | "readiness_wait_timeout" => {
                let has_timeout = name == "readiness_wait_timeout";
                expect_arity(name, args, if has_timeout { 3 } else { 2 })?;
                let Expr::Var(clock_var) = &args[0] else {
                    return Err(trap(
                        "clock_target",
                        format!("{name} expects an async-clock variable"),
                    ));
                };
                let (now, clock_timers) = match env.get(clock_var) {
                    Some(Value::AsyncClock { now, timers, .. }) => (now.clone(), timers.clone()),
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("{name} target '{clock_var}' is not an async clock"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown async clock '{clock_var}'"),
                        ));
                    }
                };
                let value = self.eval_expr(&args[1], env)?;
                let Value::Array(arms) = value else {
                    return Err(trap(
                        "readiness_wait_type",
                        format!("{name} expects a Vec[ReadinessArm]"),
                    ));
                };
                let timeout = if has_timeout {
                    let delay = self.eval_expr(&args[2], env)?.as_i64()?;
                    let delay = usize::try_from(delay)
                        .ok()
                        .filter(|delay| *delay <= MAX_CLOCK_TICK)
                        .ok_or_else(|| {
                            trap(
                                "readiness_timeout_range",
                                format!(
                                    "readiness timeout must be between 0 and {MAX_CLOCK_TICK} ticks"
                                ),
                            )
                        })?;
                    let deadline = now
                        .get()
                        .checked_add(delay)
                        .filter(|tick| *tick <= MAX_CLOCK_TICK)
                        .ok_or_else(|| {
                            trap(
                                "clock_range",
                                format!(
                                    "readiness timeout cannot exceed logical tick {MAX_CLOCK_TICK}"
                                ),
                            )
                        })?;
                    Some((delay, deadline))
                } else {
                    None
                };
                if arms.is_empty() && timeout.is_none() {
                    self.record_concurrency(
                        "reactor.wait",
                        clock_var,
                        "stalled",
                        0,
                        Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                    );
                    return Err(trap(
                        "reactor_stalled",
                        "readiness_wait has no readiness arms",
                    ));
                }
                if arms.len() > MAX_WAKE_TOKEN_SELECT_ARMS {
                    self.record_concurrency(
                        "reactor.wait",
                        clock_var,
                        "capacity_exhausted",
                        arms.len(),
                        Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                    );
                    return Err(trap(
                        "readiness_wait_capacity",
                        format!(
                            "{name} cannot inspect more than {MAX_WAKE_TOKEN_SELECT_ARMS} arms"
                        ),
                    ));
                }
                let mut sources = Vec::with_capacity(arms.len());
                for arm in arms {
                    let Value::ReadinessArm { source } = arm else {
                        return Err(trap(
                            "readiness_wait_type",
                            format!("{name} expects every arm to be a ReadinessArm"),
                        ));
                    };
                    if sources
                        .iter()
                        .any(|existing| readiness_sources_same(existing, &source))
                    {
                        return Err(trap(
                            "readiness_wait_duplicate",
                            format!(
                                "{name} contains duplicate source '{}'",
                                readiness_source_target(&source)
                            ),
                        ));
                    }
                    match &source {
                        ReadinessSource::Token {
                            id,
                            cancelled,
                            waiters,
                            timer_queue,
                            ..
                        } => {
                            if cancelled.get() {
                                return Err(trap(
                                    "readiness_arm_cancelled",
                                    format!("readiness token arm {id} is already cancelled"),
                                ));
                            }
                            if waiters.get() != 0 {
                                return Err(trap(
                                    "readiness_arm_waiters",
                                    format!(
                                        "readiness token arm {id} already has {} parked waiter(s)",
                                        waiters.get()
                                    ),
                                ));
                            }
                            if let Some(queue) = timer_queue {
                                if !std::rc::Rc::ptr_eq(queue, &clock_timers) {
                                    return Err(trap(
                                        "readiness_wait_clock",
                                        format!(
                                            "readiness timer arm {id} belongs to a different async clock"
                                        ),
                                    ));
                                }
                            }
                        }
                        ReadinessSource::Task { open, waiting, .. } => {
                            if !open.get() {
                                return Err(trap(
                                    "readiness_arm_closed",
                                    format!(
                                        "readiness task arm '{}' is already closed",
                                        readiness_source_target(&source)
                                    ),
                                ));
                            }
                            if let Some(WakeRegistration {
                                token_id,
                                timer_queue: Some(queue),
                                ..
                            }) = waiting
                            {
                                if !std::rc::Rc::ptr_eq(queue, &clock_timers) {
                                    return Err(trap(
                                        "readiness_wait_clock",
                                        format!(
                                            "readiness task timer source {token_id} belongs to a different async clock"
                                        ),
                                    ));
                                }
                            }
                        }
                        ReadinessSource::Channel { .. }
                        | ReadinessSource::ChannelSend { .. }
                        | ReadinessSource::FileRead { .. }
                        | ReadinessSource::FileCreate { .. } => {}
                    }
                    sources.push(source);
                }

                let mut winner = sources.iter().position(readiness_source_is_ready);
                if winner.is_some() {
                    self.record_concurrency(
                        "reactor.wait",
                        clock_var,
                        "ready",
                        0,
                        Some(MAX_CLOCK_TICK),
                    );
                } else {
                    let timer_ids = sources
                        .iter()
                        .filter_map(readiness_source_timer_id)
                        .collect::<BTreeSet<_>>();
                    let next_deadline = clock_timers
                        .borrow()
                        .iter()
                        .filter(|timer| {
                            timer_ids.contains(&timer.token_id) && !timer.cancelled.get()
                        })
                        .map(|timer| timer.deadline)
                        .min();
                    let (wait_deadline, arm_deadline_selected) = match (next_deadline, timeout) {
                        (Some(deadline), Some((_, timeout_deadline)))
                            if deadline <= timeout_deadline =>
                        {
                            (deadline, true)
                        }
                        (_, Some((_, timeout_deadline))) => (timeout_deadline, false),
                        (Some(deadline), None) => (deadline, true),
                        (None, None) => {
                            self.record_concurrency(
                                "reactor.wait",
                                clock_var,
                                "stalled",
                                0,
                                Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                            );
                            return Err(trap(
                                "reactor_stalled",
                                "readiness_wait has no ready arm or scheduled timer that can make progress",
                            ));
                        }
                    };
                    let previous_now = now.get();
                    now.set(wait_deadline);
                    let mut due = Vec::new();
                    {
                        let mut scheduled = clock_timers.borrow_mut();
                        let mut pending = Vec::with_capacity(scheduled.len());
                        for timer in scheduled.drain(..) {
                            if timer.deadline <= wait_deadline {
                                due.push(timer);
                            } else {
                                pending.push(timer);
                            }
                        }
                        *scheduled = pending;
                    }
                    due.sort_by_key(|timer| (timer.deadline, timer.sequence));
                    for timer in &due {
                        if timer.cancelled.get() {
                            continue;
                        }
                        let decision = if timer.signaled.replace(true) {
                            "already_signaled"
                        } else {
                            "signaled"
                        };
                        self.record_concurrency(
                            "timer.fire",
                            &timer.token_id.to_string(),
                            decision,
                            timer.waiters.get(),
                            Some(MAX_WAKE_TOKEN_WAITERS),
                        );
                    }
                    self.record_concurrency(
                        "reactor.wait",
                        clock_var,
                        "advanced",
                        wait_deadline - previous_now,
                        Some(MAX_CLOCK_TICK),
                    );
                    winner = sources.iter().position(readiness_source_is_ready);
                    if arm_deadline_selected && winner.is_none() {
                        return Err(trap(
                            "reactor_stalled",
                            format!("{name} advanced without making an arm ready"),
                        ));
                    }
                }

                let Some(winner) = winner else {
                    let Some((delay, _)) = timeout else {
                        return Err(trap(
                            "reactor_stalled",
                            "readiness_wait advanced without making an arm ready",
                        ));
                    };
                    self.record_concurrency(
                        "readiness.wait_timeout",
                        clock_var,
                        "timed_out",
                        delay,
                        Some(MAX_CLOCK_TICK),
                    );
                    return Ok(Some(option_none()));
                };
                match &sources[winner] {
                    ReadinessSource::Token {
                        id, timer_queue, ..
                    } => {
                        if let Some(queue) = timer_queue {
                            queue.borrow_mut().retain(|timer| timer.token_id != *id);
                        }
                    }
                    ReadinessSource::Task { ready, waiting, .. } => {
                        ready.set(true);
                        if let Some(WakeRegistration {
                            token_id,
                            timer_queue: Some(queue),
                            ..
                        }) = waiting
                        {
                            queue
                                .borrow_mut()
                                .retain(|timer| timer.token_id != *token_id);
                        }
                    }
                    ReadinessSource::Channel { .. }
                    | ReadinessSource::ChannelSend { .. }
                    | ReadinessSource::FileRead { .. }
                    | ReadinessSource::FileCreate { .. } => {}
                }
                for (index, source) in sources.iter().enumerate() {
                    if index == winner {
                        continue;
                    }
                    if let ReadinessSource::Token {
                        id,
                        cancelled,
                        timer_queue,
                        ..
                    } = source
                    {
                        cancelled.set(true);
                        if let Some(queue) = timer_queue {
                            queue.borrow_mut().retain(|timer| timer.token_id != *id);
                        }
                        self.record_concurrency(
                            "wake_token.cancel",
                            &id.to_string(),
                            "readiness_loser",
                            index,
                            Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                        );
                    }
                }
                self.record_concurrency(
                    if has_timeout {
                        "readiness.wait_timeout"
                    } else {
                        "readiness.wait"
                    },
                    readiness_source_target(&sources[winner]),
                    "selected",
                    winner,
                    Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                );
                if has_timeout {
                    Ok(Some(Value::Variant {
                        enum_name: "Option".to_string(),
                        variant: "Some".to_string(),
                        value: Some(Box::new(Value::Int(winner as i64))),
                    }))
                } else {
                    Ok(Some(Value::Int(winner as i64)))
                }
            }
            "wake_token_wait" => {
                expect_arity(name, args, 2)?;
                let Expr::Var(clock_var) = &args[0] else {
                    return Err(trap(
                        "clock_target",
                        "wake_token_wait expects an async-clock variable",
                    ));
                };
                let (now, clock_timers) = match env.get(clock_var) {
                    Some(Value::AsyncClock { now, timers, .. }) => (now.clone(), timers.clone()),
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("wake_token_wait target '{clock_var}' is not an async clock"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown async clock '{clock_var}'"),
                        ));
                    }
                };
                let value = self.eval_expr(&args[1], env)?;
                let Value::Array(arms) = value else {
                    return Err(trap(
                        "wake_token_wait_type",
                        "wake_token_wait expects a Vec[WakeToken]",
                    ));
                };
                if arms.is_empty() {
                    self.record_concurrency(
                        "reactor.wait",
                        clock_var,
                        "stalled",
                        0,
                        Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                    );
                    return Err(trap(
                        "reactor_stalled",
                        "wake_token_wait has no readiness arms",
                    ));
                }
                if arms.len() > MAX_WAKE_TOKEN_SELECT_ARMS {
                    self.record_concurrency(
                        "reactor.wait",
                        clock_var,
                        "capacity_exhausted",
                        arms.len(),
                        Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                    );
                    return Err(trap(
                        "wake_token_wait_capacity",
                        format!(
                            "wake_token_wait cannot inspect more than {MAX_WAKE_TOKEN_SELECT_ARMS} arms"
                        ),
                    ));
                }
                let mut tokens = Vec::with_capacity(arms.len());
                let mut ids = BTreeSet::new();
                for arm in arms {
                    let Value::WakeToken {
                        id,
                        signaled,
                        cancelled,
                        waiters,
                        timer_queue,
                    } = arm
                    else {
                        return Err(trap(
                            "wake_token_wait_type",
                            "wake_token_wait expects every arm to be a WakeToken",
                        ));
                    };
                    if !ids.insert(id) {
                        return Err(trap(
                            "wake_token_wait_duplicate",
                            format!("wake_token_wait contains duplicate token {id}"),
                        ));
                    }
                    if cancelled.get() {
                        return Err(trap(
                            "wake_token_wait_cancelled",
                            format!("wake_token_wait arm {id} is already cancelled"),
                        ));
                    }
                    if waiters.get() != 0 {
                        return Err(trap(
                            "wake_token_wait_waiters",
                            format!(
                                "wake_token_wait arm {id} already has {} parked waiter(s)",
                                waiters.get()
                            ),
                        ));
                    }
                    if let Some(queue) = &timer_queue {
                        if !std::rc::Rc::ptr_eq(queue, &clock_timers) {
                            return Err(trap(
                                "wake_token_wait_clock",
                                format!(
                                    "wake_token_wait timer arm {id} belongs to a different async clock"
                                ),
                            ));
                        }
                    }
                    tokens.push((id, signaled, cancelled, timer_queue));
                }

                let mut winner = tokens.iter().position(|(_, signaled, _, _)| signaled.get());
                if winner.is_some() {
                    self.record_concurrency(
                        "reactor.wait",
                        clock_var,
                        "ready",
                        0,
                        Some(MAX_CLOCK_TICK),
                    );
                } else {
                    let next_deadline = clock_timers
                        .borrow()
                        .iter()
                        .filter(|timer| ids.contains(&timer.token_id) && !timer.cancelled.get())
                        .map(|timer| timer.deadline)
                        .min();
                    let Some(next_deadline) = next_deadline else {
                        self.record_concurrency(
                            "reactor.wait",
                            clock_var,
                            "stalled",
                            0,
                            Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                        );
                        return Err(trap(
                            "reactor_stalled",
                            "wake_token_wait has no ready arm or scheduled timer that can make progress",
                        ));
                    };
                    let previous_now = now.get();
                    now.set(next_deadline);
                    let mut due = Vec::new();
                    {
                        let mut scheduled = clock_timers.borrow_mut();
                        let mut pending = Vec::with_capacity(scheduled.len());
                        for timer in scheduled.drain(..) {
                            if timer.deadline <= next_deadline {
                                due.push(timer);
                            } else {
                                pending.push(timer);
                            }
                        }
                        *scheduled = pending;
                    }
                    due.sort_by_key(|timer| (timer.deadline, timer.sequence));
                    for timer in &due {
                        if timer.cancelled.get() {
                            continue;
                        }
                        let decision = if timer.signaled.replace(true) {
                            "already_signaled"
                        } else {
                            "signaled"
                        };
                        self.record_concurrency(
                            "timer.fire",
                            &timer.token_id.to_string(),
                            decision,
                            timer.waiters.get(),
                            Some(MAX_WAKE_TOKEN_WAITERS),
                        );
                    }
                    self.record_concurrency(
                        "reactor.wait",
                        clock_var,
                        "advanced",
                        next_deadline - previous_now,
                        Some(MAX_CLOCK_TICK),
                    );
                    winner = tokens.iter().position(|(_, signaled, _, _)| signaled.get());
                }

                let Some(winner) = winner else {
                    return Err(trap(
                        "reactor_stalled",
                        "wake_token_wait advanced without making an arm ready",
                    ));
                };
                let winner_id = tokens[winner].0;
                if let Some(queue) = &tokens[winner].3 {
                    queue
                        .borrow_mut()
                        .retain(|timer| timer.token_id != winner_id);
                }
                for (index, (id, _, cancelled, timer_queue)) in tokens.iter().enumerate() {
                    if index == winner {
                        continue;
                    }
                    cancelled.set(true);
                    if let Some(queue) = timer_queue {
                        queue.borrow_mut().retain(|timer| timer.token_id != *id);
                    }
                    self.record_concurrency(
                        "wake_token.cancel",
                        &id.to_string(),
                        "wait_loser",
                        index,
                        Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                    );
                }
                self.record_concurrency(
                    "wake_token.wait",
                    &winner_id.to_string(),
                    "selected",
                    winner,
                    Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                );
                Ok(Some(Value::Int(winner as i64)))
            }
            "task_spawn" | "task_spawn_parked" => {
                expect_arity(name, args, 2)?;
                let callable = self.eval_expr(&args[0], env)?;
                if !matches!(callable, Value::Function(_) | Value::Closure { .. }) {
                    return Err(trap(
                        "task_not_callable",
                        format!("{name} expects a one-argument function value"),
                    ));
                }
                let input = self.eval_expr(&args[1], env)?;
                let target = match &callable {
                    Value::Function(name) => name.as_str(),
                    Value::Closure { .. } => "closure",
                    _ => unreachable!("task callable was validated"),
                };
                let (operation, decision, state) = if name == "task_spawn" {
                    ("task.spawn", "pending", TaskState::Pending)
                } else {
                    ("task.spawn_parked", "parked", TaskState::Parked)
                };
                self.record_concurrency(operation, target, decision, 1, None);
                Ok(Some(Value::Task {
                    ready: std::rc::Rc::new(std::cell::Cell::new(matches!(
                        state,
                        TaskState::Pending
                    ))),
                    open: std::rc::Rc::new(std::cell::Cell::new(true)),
                    state,
                    callable: Box::new(callable),
                    input: Box::new(input),
                    continuations: Vec::new(),
                }))
            }
            "task_spawn_on" => {
                expect_arity(name, args, 3)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "wake_token_target",
                        "task_spawn_on expects a wake-token variable",
                    ));
                };
                match env.get(var) {
                    Some(Value::WakeToken { .. }) => {}
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("task_spawn_on target '{var}' is not a wake token"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown wake token '{var}'"),
                        ));
                    }
                }
                let callable = self.eval_expr(&args[1], env)?;
                if !matches!(callable, Value::Function(_) | Value::Closure { .. }) {
                    return Err(trap(
                        "task_not_callable",
                        "task_spawn_on expects a one-argument function value",
                    ));
                }
                let input = self.eval_expr(&args[2], env)?;
                let (id, signaled, cancelled, waiters, timer_queue) = match env.get(var) {
                    Some(Value::WakeToken {
                        id,
                        signaled,
                        cancelled,
                        waiters,
                        timer_queue,
                    }) => (
                        *id,
                        signaled.clone(),
                        cancelled.clone(),
                        waiters.clone(),
                        timer_queue.clone(),
                    ),
                    _ => {
                        unreachable!("wake-token binding changed type while evaluating task values")
                    }
                };
                if cancelled.get() {
                    return Err(trap(
                        "wake_token_cancelled",
                        format!("task_spawn_on target '{var}' is cancelled"),
                    ));
                }
                let (state, decision, waiter_count) = if signaled.get() {
                    (TaskState::Pending, "ready", waiters.get())
                } else {
                    let waiter_count = waiters.get();
                    if waiter_count >= MAX_WAKE_TOKEN_WAITERS {
                        self.record_concurrency(
                            "task.spawn_on",
                            var,
                            "capacity_exhausted",
                            waiter_count,
                            Some(MAX_WAKE_TOKEN_WAITERS),
                        );
                        return Err(trap(
                            "wake_token_capacity",
                            format!(
                                "wake token '{var}' cannot register more than {MAX_WAKE_TOKEN_WAITERS} waiters"
                            ),
                        ));
                    }
                    let waiter_count = waiter_count + 1;
                    waiters.set(waiter_count);
                    (
                        TaskState::Waiting(WakeRegistration {
                            token_id: id,
                            signaled,
                            waiters,
                            timer_queue,
                        }),
                        "parked",
                        waiter_count,
                    )
                };
                self.record_concurrency(
                    "task.spawn_on",
                    var,
                    decision,
                    waiter_count,
                    Some(MAX_WAKE_TOKEN_WAITERS),
                );
                Ok(Some(Value::Task {
                    ready: std::rc::Rc::new(std::cell::Cell::new(matches!(
                        state,
                        TaskState::Pending
                    ))),
                    open: std::rc::Rc::new(std::cell::Cell::new(true)),
                    state,
                    callable: Box::new(callable),
                    input: Box::new(input),
                    continuations: Vec::new(),
                }))
            }
            "task_then" => {
                expect_arity(name, args, 2)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "task_handle_target",
                        "task_then expects a task-handle variable",
                    ));
                };
                match env.get(var) {
                    Some(Value::Task {
                        state: TaskState::Parked | TaskState::Waiting(_) | TaskState::Pending,
                        ..
                    }) => {}
                    Some(Value::Task { .. }) => {
                        return Err(trap(
                            "task_already_consumed",
                            format!("task '{var}' was already awaited, cancelled, or chained"),
                        ));
                    }
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("task_then target '{var}' is not a task"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown task handle '{var}'"),
                        ));
                    }
                }
                let continuation = self.eval_expr(&args[1], env)?;
                if !matches!(continuation, Value::Function(_) | Value::Closure { .. }) {
                    return Err(trap(
                        "task_not_callable",
                        "task_then expects a one-argument continuation",
                    ));
                }
                let task = env.get(var).cloned().ok_or_else(|| {
                    trap("unknown_symbol", format!("unknown task handle '{var}'"))
                })?;
                let Value::Task {
                    state,
                    ready,
                    open,
                    callable,
                    input,
                    mut continuations,
                } = task
                else {
                    return Err(trap(
                        "type_error",
                        format!("task_then target '{var}' is not a task"),
                    ));
                };
                if !matches!(
                    state,
                    TaskState::Parked | TaskState::Waiting(_) | TaskState::Pending
                ) {
                    return Err(trap(
                        "task_already_consumed",
                        format!("task '{var}' was closed while evaluating its continuation"),
                    ));
                }
                if continuations.len() >= MAX_TASK_CONTINUATIONS {
                    self.record_concurrency(
                        "task.then",
                        var,
                        "capacity_exhausted",
                        continuations.len(),
                        Some(MAX_TASK_CONTINUATIONS),
                    );
                    return Err(trap(
                        "task_continuation_capacity",
                        format!(
                            "task '{var}' cannot contain more than {MAX_TASK_CONTINUATIONS} continuations"
                        ),
                    ));
                }
                open.set(false);
                env.insert(
                    var.clone(),
                    Value::Task {
                        state: TaskState::Consumed,
                        ready: ready.clone(),
                        open,
                        callable: callable.clone(),
                        input: input.clone(),
                        continuations: continuations.clone(),
                    },
                );
                continuations.push(continuation);
                let depth = continuations.len();
                self.record_concurrency(
                    "task.then",
                    var,
                    "chained",
                    depth,
                    Some(MAX_TASK_CONTINUATIONS),
                );
                Ok(Some(Value::Task {
                    state,
                    ready: std::rc::Rc::new(std::cell::Cell::new(ready.get())),
                    open: std::rc::Rc::new(std::cell::Cell::new(true)),
                    callable,
                    input,
                    continuations,
                }))
            }
            "task_wait_on" => {
                expect_arity(name, args, 2)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "task_handle_target",
                        "task_wait_on expects a task-handle variable",
                    ));
                };
                let Expr::Var(token_var) = &args[1] else {
                    return Err(trap(
                        "wake_token_target",
                        "task_wait_on expects a wake-token variable",
                    ));
                };
                let (token_id, signaled, cancelled, waiters, timer_queue) = match env.get(token_var)
                {
                    Some(Value::WakeToken {
                        id,
                        signaled,
                        cancelled,
                        waiters,
                        timer_queue,
                    }) => (
                        *id,
                        signaled.clone(),
                        cancelled.clone(),
                        waiters.clone(),
                        timer_queue.clone(),
                    ),
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("task_wait_on target '{token_var}' is not a wake token"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown wake token '{token_var}'"),
                        ));
                    }
                };
                if cancelled.get() {
                    return Err(trap(
                        "wake_token_cancelled",
                        format!("task_wait_on target '{token_var}' is cancelled"),
                    ));
                }
                let task = env.get(var).cloned().ok_or_else(|| {
                    trap("unknown_symbol", format!("unknown task handle '{var}'"))
                })?;
                let Value::Task {
                    state,
                    ready,
                    open,
                    callable,
                    input,
                    continuations,
                } = task
                else {
                    return Err(trap(
                        "type_error",
                        format!("task_wait_on target '{var}' is not a task"),
                    ));
                };
                if !matches!(
                    state,
                    TaskState::Parked | TaskState::Waiting(_) | TaskState::Pending
                ) {
                    return Err(trap(
                        "task_already_consumed",
                        format!("task '{var}' was already awaited, cancelled, or rebound"),
                    ));
                }
                let reuses_registration = matches!(
                    &state,
                    TaskState::Waiting(registration) if registration.token_id == token_id
                );
                let available_waiters = waiters
                    .get()
                    .saturating_sub(usize::from(reuses_registration));
                if !signaled.get() && available_waiters >= MAX_WAKE_TOKEN_WAITERS {
                    self.record_concurrency(
                        "task.wait_on",
                        &format!("{var}@{token_var}"),
                        "capacity_exhausted",
                        waiters.get(),
                        Some(MAX_WAKE_TOKEN_WAITERS),
                    );
                    return Err(trap(
                        "wake_token_capacity",
                        format!(
                            "wake token '{token_var}' cannot register more than {MAX_WAKE_TOKEN_WAITERS} waiters"
                        ),
                    ));
                }
                if let TaskState::Waiting(registration) = &state {
                    release_wake_registration(registration);
                }
                ready.set(false);
                open.set(false);
                env.insert(
                    var.clone(),
                    Value::Task {
                        state: TaskState::Consumed,
                        ready,
                        open,
                        callable: callable.clone(),
                        input: input.clone(),
                        continuations: continuations.clone(),
                    },
                );
                let (state, decision, waiter_count) = if signaled.get() {
                    (TaskState::Pending, "ready", waiters.get())
                } else {
                    let waiter_count = waiters.get() + 1;
                    waiters.set(waiter_count);
                    (
                        TaskState::Waiting(WakeRegistration {
                            token_id,
                            signaled,
                            waiters,
                            timer_queue,
                        }),
                        "parked",
                        waiter_count,
                    )
                };
                self.record_concurrency(
                    "task.wait_on",
                    &format!("{var}@{token_var}"),
                    decision,
                    waiter_count,
                    Some(MAX_WAKE_TOKEN_WAITERS),
                );
                Ok(Some(Value::Task {
                    ready: std::rc::Rc::new(std::cell::Cell::new(matches!(
                        state,
                        TaskState::Pending
                    ))),
                    open: std::rc::Rc::new(std::cell::Cell::new(true)),
                    state,
                    callable,
                    input,
                    continuations,
                }))
            }
            "task_wake" => {
                expect_arity(name, args, 1)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "task_handle_target",
                        "task_wake expects a task-handle variable",
                    ));
                };
                let (decision, woke) = match env.get_mut(var) {
                    Some(Value::Task { state, ready, .. })
                        if matches!(state, TaskState::Parked | TaskState::Waiting(_)) =>
                    {
                        if let TaskState::Waiting(registration) = state {
                            release_wake_registration(registration);
                        }
                        *state = TaskState::Pending;
                        ready.set(true);
                        ("woken", true)
                    }
                    Some(Value::Task {
                        state: TaskState::Pending,
                        ..
                    }) => ("already_ready", false),
                    Some(Value::Task { .. }) => ("already_closed", false),
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("task_wake target '{var}' is not a task"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown task handle '{var}'"),
                        ));
                    }
                };
                self.record_concurrency("task.wake", var, decision, usize::from(woke), None);
                Ok(Some(Value::Bool(woke)))
            }
            "task_await" => {
                expect_arity(name, args, 1)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "task_handle_target",
                        "task_await expects a task-handle variable",
                    ));
                };
                let task = env.get(var).cloned().ok_or_else(|| {
                    trap("unknown_symbol", format!("unknown task handle '{var}'"))
                })?;
                let Value::Task {
                    mut state,
                    ready,
                    open,
                    callable,
                    input,
                    continuations,
                } = task
                else {
                    return Err(trap(
                        "type_error",
                        format!("task_await target '{var}' is not a task"),
                    ));
                };
                if let TaskState::Waiting(registration) = &state {
                    if !registration.signaled.get() {
                        return Err(trap(
                            "task_waiting",
                            format!(
                                "task '{var}' is waiting for wake token {} to be signaled",
                                registration.token_id
                            ),
                        ));
                    }
                    release_wake_registration(registration);
                    self.record_concurrency(
                        "task.wake_event",
                        var,
                        "woken",
                        registration.waiters.get(),
                        Some(MAX_WAKE_TOKEN_WAITERS),
                    );
                    state = TaskState::Pending;
                    ready.set(true);
                }
                match state {
                    TaskState::Parked => Err(trap(
                        "task_parked",
                        format!("task '{var}' must be woken before it can run"),
                    )),
                    TaskState::Cancelled => Err(trap(
                        "task_cancelled",
                        format!("task '{var}' was cancelled before it ran"),
                    )),
                    TaskState::Consumed => Err(trap(
                        "task_already_consumed",
                        format!("task '{var}' was already awaited or cancelled"),
                    )),
                    TaskState::Pending => {
                        ready.set(false);
                        open.set(false);
                        env.insert(
                            var.clone(),
                            Value::Task {
                                state: TaskState::Consumed,
                                ready: ready.clone(),
                                open: open.clone(),
                                callable: callable.clone(),
                                input: input.clone(),
                                continuations: continuations.clone(),
                            },
                        );
                        let result = self.execute_task_chain(*callable, *input, continuations, var);
                        self.record_concurrency(
                            "task.await",
                            var,
                            if result.is_ok() { "completed" } else { "error" },
                            usize::from(result.is_ok()),
                            None,
                        );
                        Ok(Some(result?))
                    }
                    TaskState::Waiting(_) => {
                        unreachable!("waiting task state was resolved before execution")
                    }
                }
            }
            "task_poll" => {
                expect_arity(name, args, 1)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "task_handle_target",
                        "task_poll expects a task-handle variable",
                    ));
                };
                let task = env.get(var).cloned().ok_or_else(|| {
                    trap("unknown_symbol", format!("unknown task handle '{var}'"))
                })?;
                let Value::Task {
                    mut state,
                    ready,
                    open,
                    callable,
                    input,
                    continuations,
                } = task
                else {
                    return Err(trap(
                        "type_error",
                        format!("task_poll target '{var}' is not a task"),
                    ));
                };
                if let TaskState::Waiting(registration) = &state {
                    if !registration.signaled.get() {
                        self.record_concurrency(
                            "task.poll",
                            var,
                            "waiting",
                            registration.waiters.get(),
                            Some(MAX_WAKE_TOKEN_WAITERS),
                        );
                        return Ok(Some(option_none()));
                    }
                    release_wake_registration(registration);
                    self.record_concurrency(
                        "task.wake_event",
                        var,
                        "woken",
                        registration.waiters.get(),
                        Some(MAX_WAKE_TOKEN_WAITERS),
                    );
                    state = TaskState::Pending;
                    ready.set(true);
                }
                match state {
                    TaskState::Parked => {
                        self.record_concurrency("task.poll", var, "parked", 0, None);
                        Ok(Some(option_none()))
                    }
                    TaskState::Cancelled => Err(trap(
                        "task_cancelled",
                        format!("task '{var}' was cancelled before it ran"),
                    )),
                    TaskState::Consumed => Err(trap(
                        "task_already_consumed",
                        format!("task '{var}' was already completed or cancelled"),
                    )),
                    TaskState::Pending => {
                        ready.set(false);
                        open.set(false);
                        env.insert(
                            var.clone(),
                            Value::Task {
                                state: TaskState::Consumed,
                                ready: ready.clone(),
                                open: open.clone(),
                                callable: callable.clone(),
                                input: input.clone(),
                                continuations: continuations.clone(),
                            },
                        );
                        let result = self.execute_task_chain(*callable, *input, continuations, var);
                        self.record_concurrency(
                            "task.poll",
                            var,
                            if result.is_ok() { "completed" } else { "error" },
                            usize::from(result.is_ok()),
                            None,
                        );
                        Ok(Some(Value::Variant {
                            enum_name: "Option".to_string(),
                            variant: "Some".to_string(),
                            value: Some(Box::new(result?)),
                        }))
                    }
                    TaskState::Waiting(_) => {
                        unreachable!("waiting task state was resolved before polling")
                    }
                }
            }
            "task_wait" => {
                expect_arity(name, args, 2)?;
                let Expr::Var(clock_var) = &args[0] else {
                    return Err(trap(
                        "clock_target",
                        "task_wait expects an async-clock variable",
                    ));
                };
                let Expr::Var(var) = &args[1] else {
                    return Err(trap(
                        "task_handle_target",
                        "task_wait expects a task-handle variable",
                    ));
                };
                let (now, clock_timers) = match env.get(clock_var) {
                    Some(Value::AsyncClock { now, timers, .. }) => (now.clone(), timers.clone()),
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("task_wait target '{clock_var}' is not an async clock"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown async clock '{clock_var}'"),
                        ));
                    }
                };
                let task = env.get(var).cloned().ok_or_else(|| {
                    trap("unknown_symbol", format!("unknown task handle '{var}'"))
                })?;
                let Value::Task {
                    mut state,
                    ready,
                    open,
                    callable,
                    input,
                    continuations,
                } = task
                else {
                    return Err(trap(
                        "type_error",
                        format!("task_wait target '{var}' is not a task"),
                    ));
                };
                let mut reactor_wait_recorded = false;
                if let TaskState::Waiting(registration) = &state {
                    if let Some(queue) = &registration.timer_queue {
                        if !std::rc::Rc::ptr_eq(queue, &clock_timers) {
                            return Err(trap(
                                "task_wait_clock",
                                format!(
                                    "task '{var}' timer source {} belongs to a different async clock",
                                    registration.token_id
                                ),
                            ));
                        }
                    }
                    if !registration.signaled.get() {
                        let next_deadline = registration.timer_queue.as_ref().and_then(|queue| {
                            queue
                                .borrow()
                                .iter()
                                .filter(|timer| {
                                    timer.token_id == registration.token_id
                                        && !timer.cancelled.get()
                                })
                                .map(|timer| timer.deadline)
                                .min()
                        });
                        let Some(next_deadline) = next_deadline else {
                            self.record_concurrency(
                                "reactor.wait",
                                clock_var,
                                "stalled",
                                0,
                                Some(MAX_CLOCK_TICK),
                            );
                            self.record_concurrency("task.wait", var, "stalled", 0, None);
                            return Err(trap(
                                "reactor_stalled",
                                format!(
                                    "task '{var}' has no ready or scheduled timer source that can make progress"
                                ),
                            ));
                        };
                        let previous_now = now.get();
                        now.set(next_deadline);
                        let mut due = Vec::new();
                        {
                            let mut scheduled = clock_timers.borrow_mut();
                            let mut pending = Vec::with_capacity(scheduled.len());
                            for timer in scheduled.drain(..) {
                                if timer.deadline <= next_deadline {
                                    due.push(timer);
                                } else {
                                    pending.push(timer);
                                }
                            }
                            *scheduled = pending;
                        }
                        due.sort_by_key(|timer| (timer.deadline, timer.sequence));
                        for timer in &due {
                            if timer.cancelled.get() {
                                continue;
                            }
                            let decision = if timer.signaled.replace(true) {
                                "already_signaled"
                            } else {
                                "signaled"
                            };
                            self.record_concurrency(
                                "timer.fire",
                                &timer.token_id.to_string(),
                                decision,
                                timer.waiters.get(),
                                Some(MAX_WAKE_TOKEN_WAITERS),
                            );
                        }
                        self.record_concurrency(
                            "reactor.wait",
                            clock_var,
                            "advanced",
                            next_deadline - previous_now,
                            Some(MAX_CLOCK_TICK),
                        );
                        reactor_wait_recorded = true;
                    } else {
                        self.record_concurrency(
                            "reactor.wait",
                            clock_var,
                            "ready",
                            0,
                            Some(MAX_CLOCK_TICK),
                        );
                        reactor_wait_recorded = true;
                    }
                    if !registration.signaled.get() {
                        return Err(trap(
                            "reactor_stalled",
                            format!("task_wait advanced without making task '{var}' ready"),
                        ));
                    }
                    if let Some(queue) = &registration.timer_queue {
                        queue
                            .borrow_mut()
                            .retain(|timer| timer.token_id != registration.token_id);
                    }
                    release_wake_registration(registration);
                    self.record_concurrency(
                        "task.wake_event",
                        var,
                        "woken",
                        registration.waiters.get(),
                        Some(MAX_WAKE_TOKEN_WAITERS),
                    );
                    state = TaskState::Pending;
                    ready.set(true);
                }
                match state {
                    TaskState::Parked => {
                        self.record_concurrency(
                            "reactor.wait",
                            clock_var,
                            "stalled",
                            0,
                            Some(MAX_CLOCK_TICK),
                        );
                        self.record_concurrency("task.wait", var, "stalled", 0, None);
                        Err(trap(
                            "reactor_stalled",
                            format!("task '{var}' is parked without a represented wake source"),
                        ))
                    }
                    TaskState::Cancelled => Err(trap(
                        "task_cancelled",
                        format!("task '{var}' was cancelled before it ran"),
                    )),
                    TaskState::Consumed => Err(trap(
                        "task_already_consumed",
                        format!("task '{var}' was already completed or cancelled"),
                    )),
                    TaskState::Pending => {
                        if !reactor_wait_recorded {
                            self.record_concurrency(
                                "reactor.wait",
                                clock_var,
                                "ready",
                                0,
                                Some(MAX_CLOCK_TICK),
                            );
                        }
                        ready.set(false);
                        open.set(false);
                        env.insert(
                            var.clone(),
                            Value::Task {
                                state: TaskState::Consumed,
                                ready: ready.clone(),
                                open: open.clone(),
                                callable: callable.clone(),
                                input: input.clone(),
                                continuations: continuations.clone(),
                            },
                        );
                        let result = self.execute_task_chain(*callable, *input, continuations, var);
                        self.record_concurrency(
                            "task.wait",
                            var,
                            if result.is_ok() { "completed" } else { "error" },
                            usize::from(result.is_ok()),
                            None,
                        );
                        Ok(Some(result?))
                    }
                    TaskState::Waiting(_) => {
                        unreachable!("waiting task state was resolved before blocking wait")
                    }
                }
            }
            "task_timeout" => {
                expect_arity(name, args, 3)?;
                let Expr::Var(clock_var) = &args[0] else {
                    return Err(trap(
                        "clock_target",
                        "task_timeout expects an async-clock variable",
                    ));
                };
                let Expr::Var(var) = &args[1] else {
                    return Err(trap(
                        "task_handle_target",
                        "task_timeout expects a task-handle variable",
                    ));
                };
                match env.get(clock_var) {
                    Some(Value::AsyncClock { .. }) => {}
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("task_timeout target '{clock_var}' is not an async clock"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown async clock '{clock_var}'"),
                        ));
                    }
                }
                match env.get(var) {
                    Some(Value::Task { .. }) => {}
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("task_timeout target '{var}' is not a task"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown task handle '{var}'"),
                        ));
                    }
                }
                let delay = self.eval_expr(&args[2], env)?.as_i64()?;
                let delay = usize::try_from(delay)
                    .ok()
                    .filter(|delay| *delay <= MAX_CLOCK_TICK)
                    .ok_or_else(|| {
                        trap(
                            "task_timeout_range",
                            format!("task timeout must be between 0 and {MAX_CLOCK_TICK} ticks"),
                        )
                    })?;
                let (now, clock_timers) = match env.get(clock_var) {
                    Some(Value::AsyncClock { now, timers, .. }) => (now.clone(), timers.clone()),
                    _ => unreachable!("async-clock binding changed type while evaluating timeout"),
                };
                let timeout_deadline = now
                    .get()
                    .checked_add(delay)
                    .filter(|tick| *tick <= MAX_CLOCK_TICK)
                    .ok_or_else(|| {
                        trap(
                            "clock_range",
                            format!("task timeout cannot exceed logical tick {MAX_CLOCK_TICK}"),
                        )
                    })?;
                let task = env.get(var).cloned().ok_or_else(|| {
                    trap("unknown_symbol", format!("unknown task handle '{var}'"))
                })?;
                let Value::Task {
                    mut state,
                    ready,
                    open,
                    callable,
                    input,
                    continuations,
                } = task
                else {
                    unreachable!("task binding changed type while evaluating timeout")
                };
                if !open.get() || matches!(state, TaskState::Cancelled | TaskState::Consumed) {
                    return Err(trap(
                        "task_already_consumed",
                        format!("task '{var}' was already completed or cancelled"),
                    ));
                }
                if let TaskState::Waiting(registration) = &state {
                    if let Some(queue) = &registration.timer_queue {
                        if !std::rc::Rc::ptr_eq(queue, &clock_timers) {
                            return Err(trap(
                                "task_timeout_clock",
                                format!(
                                    "task '{var}' timer source {} belongs to a different async clock",
                                    registration.token_id
                                ),
                            ));
                        }
                    }
                }

                let mut task_won = matches!(state, TaskState::Pending)
                    || matches!(
                        &state,
                        TaskState::Waiting(registration) if registration.signaled.get()
                    );
                if task_won {
                    self.record_concurrency(
                        "reactor.wait",
                        clock_var,
                        "ready",
                        0,
                        Some(MAX_CLOCK_TICK),
                    );
                } else {
                    let task_deadline = match &state {
                        TaskState::Waiting(registration) if registration.timer_queue.is_some() => {
                            clock_timers
                                .borrow()
                                .iter()
                                .filter(|timer| {
                                    timer.token_id == registration.token_id
                                        && !timer.cancelled.get()
                                })
                                .map(|timer| timer.deadline)
                                .min()
                        }
                        _ => None,
                    };
                    let task_deadline =
                        task_deadline.filter(|deadline| *deadline <= timeout_deadline);
                    let wait_deadline = task_deadline.unwrap_or(timeout_deadline);
                    let previous_now = now.get();
                    now.set(wait_deadline);
                    let mut due = Vec::new();
                    {
                        let mut scheduled = clock_timers.borrow_mut();
                        let mut pending = Vec::with_capacity(scheduled.len());
                        for timer in scheduled.drain(..) {
                            if timer.deadline <= wait_deadline {
                                due.push(timer);
                            } else {
                                pending.push(timer);
                            }
                        }
                        *scheduled = pending;
                    }
                    due.sort_by_key(|timer| (timer.deadline, timer.sequence));
                    for timer in &due {
                        if timer.cancelled.get() {
                            continue;
                        }
                        let decision = if timer.signaled.replace(true) {
                            "already_signaled"
                        } else {
                            "signaled"
                        };
                        self.record_concurrency(
                            "timer.fire",
                            &timer.token_id.to_string(),
                            decision,
                            timer.waiters.get(),
                            Some(MAX_WAKE_TOKEN_WAITERS),
                        );
                    }
                    self.record_concurrency(
                        "reactor.wait",
                        clock_var,
                        "advanced",
                        wait_deadline - previous_now,
                        Some(MAX_CLOCK_TICK),
                    );
                    task_won = task_deadline.is_some()
                        && matches!(
                            &state,
                            TaskState::Waiting(registration) if registration.signaled.get()
                        );
                    if task_deadline.is_some() && !task_won {
                        return Err(trap(
                            "reactor_stalled",
                            format!("task_timeout advanced without making task '{var}' ready"),
                        ));
                    }
                }

                if task_won {
                    if let TaskState::Waiting(registration) = &state {
                        if let Some(queue) = &registration.timer_queue {
                            queue
                                .borrow_mut()
                                .retain(|timer| timer.token_id != registration.token_id);
                        }
                        release_wake_registration(registration);
                        self.record_concurrency(
                            "task.wake_event",
                            var,
                            "woken",
                            registration.waiters.get(),
                            Some(MAX_WAKE_TOKEN_WAITERS),
                        );
                        state = TaskState::Pending;
                        ready.set(true);
                    }
                    debug_assert_eq!(state, TaskState::Pending);
                    ready.set(false);
                    open.set(false);
                    env.insert(
                        var.clone(),
                        Value::Task {
                            state: TaskState::Consumed,
                            ready: ready.clone(),
                            open: open.clone(),
                            callable: callable.clone(),
                            input: input.clone(),
                            continuations: continuations.clone(),
                        },
                    );
                    let result = self.execute_task_chain(*callable, *input, continuations, var);
                    self.record_concurrency(
                        "task.timeout",
                        var,
                        if result.is_ok() { "completed" } else { "error" },
                        delay,
                        Some(MAX_CLOCK_TICK),
                    );
                    Ok(Some(Value::Variant {
                        enum_name: "Option".to_string(),
                        variant: "Some".to_string(),
                        value: Some(Box::new(result?)),
                    }))
                } else {
                    if let TaskState::Waiting(registration) = &state {
                        release_wake_registration(registration);
                    }
                    ready.set(false);
                    open.set(false);
                    env.insert(
                        var.clone(),
                        Value::Task {
                            state: TaskState::Cancelled,
                            ready,
                            open,
                            callable,
                            input,
                            continuations,
                        },
                    );
                    self.record_concurrency("task.cancel", var, "timeout", 0, None);
                    self.record_concurrency(
                        "task.timeout",
                        var,
                        "timed_out",
                        delay,
                        Some(MAX_CLOCK_TICK),
                    );
                    Ok(Some(option_none()))
                }
            }
            "task_race" => {
                expect_arity(name, args, 2)?;
                let Expr::Var(clock_var) = &args[0] else {
                    return Err(trap(
                        "clock_target",
                        "task_race expects an async-clock variable",
                    ));
                };
                let Expr::Var(tasks_var) = &args[1] else {
                    return Err(trap(
                        "task_race_target",
                        "task_race expects a task-vector variable",
                    ));
                };
                let (now, clock_timers) = match env.get(clock_var) {
                    Some(Value::AsyncClock { now, timers, .. }) => (now.clone(), timers.clone()),
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("task_race target '{clock_var}' is not an async clock"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown async clock '{clock_var}'"),
                        ));
                    }
                };
                let tasks = env.get(tasks_var).cloned().ok_or_else(|| {
                    trap(
                        "unknown_symbol",
                        format!("unknown task vector '{tasks_var}'"),
                    )
                })?;
                let Value::Array(tasks) = tasks else {
                    return Err(trap(
                        "task_race_type",
                        format!("task_race target '{tasks_var}' is not a task vector"),
                    ));
                };
                if tasks.is_empty() {
                    self.record_concurrency(
                        "task.race",
                        tasks_var,
                        "empty",
                        0,
                        Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                    );
                    return Err(trap(
                        "task_race_empty",
                        "task_race requires at least one task",
                    ));
                }
                if tasks.len() > MAX_WAKE_TOKEN_SELECT_ARMS {
                    self.record_concurrency(
                        "task.race",
                        tasks_var,
                        "capacity_exhausted",
                        tasks.len(),
                        Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                    );
                    return Err(trap(
                        "task_race_capacity",
                        format!(
                            "task_race cannot inspect more than {MAX_WAKE_TOKEN_SELECT_ARMS} tasks"
                        ),
                    ));
                }

                let mut identities = Vec::with_capacity(tasks.len());
                for (index, task) in tasks.iter().enumerate() {
                    let Value::Task { state, open, .. } = task else {
                        return Err(trap(
                            "task_race_type",
                            format!("task_race input {index} is not a task"),
                        ));
                    };
                    if !open.get() || matches!(state, TaskState::Cancelled | TaskState::Consumed) {
                        return Err(trap(
                            "task_race_closed",
                            format!("task_race input {index} is already closed"),
                        ));
                    }
                    if identities
                        .iter()
                        .any(|identity| std::rc::Rc::ptr_eq(identity, open))
                    {
                        return Err(trap(
                            "task_race_duplicate",
                            format!("task_race input {index} duplicates an earlier task"),
                        ));
                    }
                    identities.push(open.clone());
                    if let TaskState::Waiting(registration) = state {
                        if let Some(queue) = &registration.timer_queue {
                            if !std::rc::Rc::ptr_eq(queue, &clock_timers) {
                                return Err(trap(
                                    "task_race_clock",
                                    format!(
                                        "task_race input {index} timer source {} belongs to a different async clock",
                                        registration.token_id
                                    ),
                                ));
                            }
                        }
                    }
                }

                let task_is_ready = |task: &Value| match task {
                    Value::Task {
                        state: TaskState::Pending,
                        ..
                    } => true,
                    Value::Task {
                        state: TaskState::Waiting(registration),
                        ..
                    } => registration.signaled.get(),
                    _ => false,
                };
                let mut winner = tasks.iter().position(task_is_ready);
                if winner.is_some() {
                    self.record_concurrency(
                        "reactor.wait",
                        clock_var,
                        "ready",
                        0,
                        Some(MAX_CLOCK_TICK),
                    );
                } else {
                    let timer_ids = tasks
                        .iter()
                        .filter_map(|task| match task {
                            Value::Task {
                                state: TaskState::Waiting(registration),
                                ..
                            } if !registration.signaled.get()
                                && registration.timer_queue.is_some() =>
                            {
                                Some(registration.token_id)
                            }
                            _ => None,
                        })
                        .collect::<BTreeSet<_>>();
                    let next_deadline = clock_timers
                        .borrow()
                        .iter()
                        .filter(|timer| {
                            timer_ids.contains(&timer.token_id) && !timer.cancelled.get()
                        })
                        .map(|timer| timer.deadline)
                        .min();
                    let Some(next_deadline) = next_deadline else {
                        self.record_concurrency(
                            "reactor.wait",
                            clock_var,
                            "stalled",
                            0,
                            Some(MAX_CLOCK_TICK),
                        );
                        self.record_concurrency(
                            "task.race",
                            tasks_var,
                            "stalled",
                            0,
                            Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                        );
                        return Err(trap(
                            "reactor_stalled",
                            "task_race has no ready task or scheduled timer that can make progress",
                        ));
                    };
                    let previous_now = now.get();
                    now.set(next_deadline);
                    let mut due = Vec::new();
                    {
                        let mut scheduled = clock_timers.borrow_mut();
                        let mut pending = Vec::with_capacity(scheduled.len());
                        for timer in scheduled.drain(..) {
                            if timer.deadline <= next_deadline {
                                due.push(timer);
                            } else {
                                pending.push(timer);
                            }
                        }
                        *scheduled = pending;
                    }
                    due.sort_by_key(|timer| (timer.deadline, timer.sequence));
                    for timer in &due {
                        if timer.cancelled.get() {
                            continue;
                        }
                        let decision = if timer.signaled.replace(true) {
                            "already_signaled"
                        } else {
                            "signaled"
                        };
                        self.record_concurrency(
                            "timer.fire",
                            &timer.token_id.to_string(),
                            decision,
                            timer.waiters.get(),
                            Some(MAX_WAKE_TOKEN_WAITERS),
                        );
                    }
                    self.record_concurrency(
                        "reactor.wait",
                        clock_var,
                        "advanced",
                        next_deadline - previous_now,
                        Some(MAX_CLOCK_TICK),
                    );
                    winner = tasks.iter().position(task_is_ready);
                }

                let Some(winner) = winner else {
                    return Err(trap(
                        "reactor_stalled",
                        "task_race advanced without making a task ready",
                    ));
                };
                let task_count = tasks.len();
                let mut closed_tasks = Vec::with_capacity(task_count);
                let mut winner_work = None;
                for (index, task) in tasks.into_iter().enumerate() {
                    let Value::Task {
                        state,
                        ready,
                        open,
                        callable,
                        input,
                        continuations,
                    } = task
                    else {
                        unreachable!("task_race inputs were validated before selection")
                    };
                    let target = format!("{tasks_var}[{index}]");
                    if index == winner {
                        if let TaskState::Waiting(registration) = &state {
                            if let Some(queue) = &registration.timer_queue {
                                queue
                                    .borrow_mut()
                                    .retain(|timer| timer.token_id != registration.token_id);
                            }
                            release_wake_registration(registration);
                            self.record_concurrency(
                                "task.wake_event",
                                &target,
                                "woken",
                                registration.waiters.get(),
                                Some(MAX_WAKE_TOKEN_WAITERS),
                            );
                        }
                        ready.set(false);
                        open.set(false);
                        closed_tasks.push(Value::Task {
                            state: TaskState::Consumed,
                            ready,
                            open,
                            callable: callable.clone(),
                            input: input.clone(),
                            continuations: continuations.clone(),
                        });
                        winner_work = Some((callable, input, continuations, target));
                    } else {
                        if let TaskState::Waiting(registration) = &state {
                            release_wake_registration(registration);
                        }
                        ready.set(false);
                        open.set(false);
                        closed_tasks.push(Value::Task {
                            state: TaskState::Cancelled,
                            ready,
                            open,
                            callable,
                            input,
                            continuations,
                        });
                        self.record_concurrency(
                            "task.cancel",
                            &target,
                            "race_loser",
                            index,
                            Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                        );
                    }
                }
                env.insert(tasks_var.clone(), Value::Array(closed_tasks));
                let (callable, input, continuations, target) =
                    winner_work.expect("task_race selected one validated task");
                let result = self.execute_task_chain(*callable, *input, continuations, &target);
                self.record_concurrency(
                    "task.race",
                    tasks_var,
                    if result.is_ok() { "completed" } else { "error" },
                    winner,
                    Some(MAX_WAKE_TOKEN_SELECT_ARMS),
                );
                Ok(Some(result?))
            }
            "task_cancel" => {
                expect_arity(name, args, 1)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "task_handle_target",
                        "task_cancel expects a task-handle variable",
                    ));
                };
                let (decision, cancelled) = match env.get_mut(var) {
                    Some(Value::Task {
                        state, ready, open, ..
                    }) if matches!(
                        state,
                        TaskState::Parked | TaskState::Waiting(_) | TaskState::Pending
                    ) =>
                    {
                        if let TaskState::Waiting(registration) = state {
                            release_wake_registration(registration);
                        }
                        *state = TaskState::Cancelled;
                        ready.set(false);
                        open.set(false);
                        ("cancelled", true)
                    }
                    Some(Value::Task { .. }) => ("already_closed", false),
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("task_cancel target '{var}' is not a task"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown task handle '{var}'"),
                        ));
                    }
                };
                self.record_concurrency("task.cancel", var, decision, usize::from(cancelled), None);
                Ok(Some(Value::Bool(cancelled)))
            }
            "task_group_new" => {
                expect_arity(name, args, 1)?;
                let capacity = self.eval_expr(&args[0], env)?.as_i64()?;
                let capacity = usize::try_from(capacity)
                    .ok()
                    .filter(|value| (1..=MAX_TASK_GROUP_TASKS).contains(value))
                    .ok_or_else(|| {
                        trap(
                            "task_group_capacity",
                            format!(
                                "task group capacity must be between 1 and {MAX_TASK_GROUP_TASKS}"
                            ),
                        )
                    })?;
                self.record_concurrency("task_group.new", "", "active", 0, Some(capacity));
                Ok(Some(Value::TaskGroup {
                    state: TaskGroupState::Active,
                    capacity,
                    tasks: Vec::new(),
                }))
            }
            "task_group_spawn" => {
                expect_arity(name, args, 3)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "task_group_target",
                        "task_group_spawn expects a task-group variable",
                    ));
                };
                let capacity = match env.get(var) {
                    Some(Value::TaskGroup {
                        state: TaskGroupState::Active,
                        capacity,
                        ..
                    }) => *capacity,
                    Some(Value::TaskGroup { .. }) => {
                        return Err(trap(
                            "task_group_closed",
                            format!("task group '{var}' was already awaited or cancelled"),
                        ))
                    }
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("task_group_spawn target '{var}' is not a task group"),
                        ))
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown task group '{var}'"),
                        ))
                    }
                };
                let callable = self.eval_expr(&args[1], env)?;
                if !matches!(callable, Value::Function(_) | Value::Closure { .. }) {
                    return Err(trap(
                        "task_not_callable",
                        "task_group_spawn expects a one-argument function value",
                    ));
                }
                let input = self.eval_expr(&args[2], env)?;
                let (full, child_count) = match env.get(var) {
                    Some(Value::TaskGroup {
                        state: TaskGroupState::Active,
                        capacity,
                        tasks,
                    }) => (tasks.len() >= *capacity, tasks.len()),
                    Some(Value::TaskGroup { .. }) => {
                        return Err(trap(
                            "task_group_closed",
                            format!(
                                "task group '{var}' was awaited or cancelled while evaluating child values"
                            ),
                        ));
                    }
                    _ => unreachable!(
                        "task group binding changed type while evaluating child values"
                    ),
                };
                if full {
                    self.record_concurrency(
                        "task_group.spawn",
                        var,
                        "capacity_exhausted",
                        child_count,
                        Some(capacity),
                    );
                    return Ok(Some(Value::Bool(false)));
                }
                let Some(Value::TaskGroup { tasks, .. }) = env.get_mut(var) else {
                    unreachable!("task group was validated before evaluating child values")
                };
                tasks.push(Value::Task {
                    state: TaskState::Pending,
                    ready: std::rc::Rc::new(std::cell::Cell::new(true)),
                    open: std::rc::Rc::new(std::cell::Cell::new(true)),
                    callable: Box::new(callable),
                    input: Box::new(input),
                    continuations: Vec::new(),
                });
                let child_count = tasks.len();
                self.record_concurrency(
                    "task_group.spawn",
                    var,
                    "accepted",
                    child_count,
                    Some(capacity),
                );
                Ok(Some(Value::Bool(true)))
            }
            "task_group_spawn_wait" => {
                expect_arity(name, args, 3)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "task_group_target",
                        "task_group_spawn_wait expects a task-group variable",
                    ));
                };
                let capacity = match env.get(var) {
                    Some(Value::TaskGroup {
                        state: TaskGroupState::Active,
                        capacity,
                        ..
                    }) => *capacity,
                    Some(Value::TaskGroup { .. }) => {
                        return Err(trap(
                            "task_group_closed",
                            format!("task group '{var}' was already awaited or cancelled"),
                        ));
                    }
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("task_group_spawn_wait target '{var}' is not a task group"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown task group '{var}'"),
                        ));
                    }
                };
                let callable = self.eval_expr(&args[1], env)?;
                if !matches!(callable, Value::Function(_) | Value::Closure { .. }) {
                    return Err(trap(
                        "task_not_callable",
                        "task_group_spawn_wait expects a one-argument function value",
                    ));
                }
                let input = self.eval_expr(&args[2], env)?;
                let full = match env.get(var) {
                    Some(Value::TaskGroup {
                        state: TaskGroupState::Active,
                        capacity,
                        tasks,
                    }) => tasks.len() >= *capacity,
                    Some(Value::TaskGroup { .. }) => {
                        return Err(trap(
                            "task_group_closed",
                            format!(
                                "task group '{var}' was awaited or cancelled while evaluating child values"
                            ),
                        ));
                    }
                    _ => unreachable!(
                        "task group binding changed type while evaluating child values"
                    ),
                };
                let completed = if full {
                    let oldest = match env.get_mut(var) {
                        Some(Value::TaskGroup { tasks, .. }) => tasks.remove(0),
                        _ => {
                            unreachable!("task group was validated before evaluating child values")
                        }
                    };
                    let Value::Task {
                        state: TaskState::Pending,
                        callable,
                        input,
                        ..
                    } = oldest
                    else {
                        return Err(trap(
                            "task_group_child_state",
                            "task group contained a non-pending child",
                        ));
                    };
                    let result = self.execute_task_callable(*callable, *input);
                    if result.is_err() {
                        let remaining = match env.get(var) {
                            Some(Value::TaskGroup { tasks, .. }) => tasks.len(),
                            _ => unreachable!("task group remained valid while advancing a child"),
                        };
                        self.record_concurrency(
                            "task_group.spawn_wait",
                            var,
                            "error",
                            remaining,
                            Some(capacity),
                        );
                    }
                    Some(result?)
                } else {
                    None
                };
                let Some(Value::TaskGroup { tasks, .. }) = env.get_mut(var) else {
                    unreachable!("task group remained valid while applying backpressure")
                };
                tasks.push(Value::Task {
                    state: TaskState::Pending,
                    ready: std::rc::Rc::new(std::cell::Cell::new(true)),
                    open: std::rc::Rc::new(std::cell::Cell::new(true)),
                    callable: Box::new(callable),
                    input: Box::new(input),
                    continuations: Vec::new(),
                });
                let child_count = tasks.len();
                self.record_concurrency(
                    "task_group.spawn_wait",
                    var,
                    if completed.is_some() {
                        "capacity_released"
                    } else {
                        "accepted"
                    },
                    child_count,
                    Some(capacity),
                );
                Ok(Some(Value::Variant {
                    enum_name: "Option".to_string(),
                    variant: if completed.is_some() {
                        "Some".to_string()
                    } else {
                        "None".to_string()
                    },
                    value: completed.map(Box::new),
                }))
            }
            "task_group_await_all" => {
                expect_arity(name, args, 1)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "task_group_target",
                        "task_group_await_all expects a task-group variable",
                    ));
                };
                let (capacity, tasks) = match env.get_mut(var) {
                    Some(Value::TaskGroup {
                        state: TaskGroupState::Active,
                        capacity,
                        tasks,
                    }) => {
                        let tasks = std::mem::take(tasks);
                        let capacity = *capacity;
                        if let Some(Value::TaskGroup { state, .. }) = env.get_mut(var) {
                            *state = TaskGroupState::Consumed;
                        }
                        (capacity, tasks)
                    }
                    Some(Value::TaskGroup { .. }) => {
                        return Err(trap(
                            "task_group_closed",
                            format!("task group '{var}' was already awaited or cancelled"),
                        ));
                    }
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("task_group_await_all target '{var}' is not a task group"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown task group '{var}'"),
                        ));
                    }
                };
                let mut results = Vec::with_capacity(tasks.len());
                for task in tasks {
                    let Value::Task {
                        state: TaskState::Pending,
                        callable,
                        input,
                        ..
                    } = task
                    else {
                        return Err(trap(
                            "task_group_child_state",
                            "task group contained a non-pending child",
                        ));
                    };
                    results.push(self.execute_task_callable(*callable, *input)?);
                }
                self.record_concurrency(
                    "task_group.await_all",
                    var,
                    "completed",
                    results.len(),
                    Some(capacity),
                );
                Ok(Some(Value::Array(results)))
            }
            "task_group_await_next" => {
                expect_arity(name, args, 1)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "task_group_target",
                        "task_group_await_next expects a task-group variable",
                    ));
                };
                let (task, remaining, capacity) = match env.get_mut(var) {
                    Some(Value::TaskGroup {
                        state: TaskGroupState::Active,
                        tasks,
                        capacity,
                    }) => {
                        if tasks.is_empty() {
                            self.record_concurrency(
                                "task_group.await_next",
                                var,
                                "empty",
                                0,
                                Some(*capacity),
                            );
                            return Ok(Some(Value::Variant {
                                enum_name: "Option".to_string(),
                                variant: "None".to_string(),
                                value: None,
                            }));
                        }
                        let task = tasks.remove(0);
                        (task, tasks.len(), *capacity)
                    }
                    Some(Value::TaskGroup { .. }) => {
                        return Err(trap(
                            "task_group_closed",
                            format!("task group '{var}' was already awaited or cancelled"),
                        ));
                    }
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("task_group_await_next target '{var}' is not a task group"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown task group '{var}'"),
                        ));
                    }
                };
                let Value::Task {
                    state: TaskState::Pending,
                    callable,
                    input,
                    ..
                } = task
                else {
                    return Err(trap(
                        "task_group_child_state",
                        "task group contained a non-pending child",
                    ));
                };
                let result = self.execute_task_callable(*callable, *input);
                self.record_concurrency(
                    "task_group.await_next",
                    var,
                    if result.is_ok() { "completed" } else { "error" },
                    remaining,
                    Some(capacity),
                );
                Ok(Some(Value::Variant {
                    enum_name: "Option".to_string(),
                    variant: "Some".to_string(),
                    value: Some(Box::new(result?)),
                }))
            }
            "task_group_cancel" => {
                expect_arity(name, args, 1)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "task_group_target",
                        "task_group_cancel expects a task-group variable",
                    ));
                };
                let (decision, cancelled, capacity) = match env.get_mut(var) {
                    Some(Value::TaskGroup {
                        state,
                        tasks,
                        capacity,
                    }) if *state == TaskGroupState::Active => {
                        let mut cancelled = 0usize;
                        for task in tasks {
                            if let Value::Task {
                                state, ready, open, ..
                            } = task
                            {
                                if *state == TaskState::Pending {
                                    *state = TaskState::Cancelled;
                                    ready.set(false);
                                    open.set(false);
                                    cancelled += 1;
                                }
                            }
                        }
                        *state = TaskGroupState::Cancelled;
                        ("cancelled", cancelled, *capacity)
                    }
                    Some(Value::TaskGroup { capacity, .. }) => ("already_closed", 0, *capacity),
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("task_group_cancel target '{var}' is not a task group"),
                        ));
                    }
                    None => {
                        return Err(trap(
                            "unknown_symbol",
                            format!("unknown task group '{var}'"),
                        ));
                    }
                };
                self.record_concurrency(
                    "task_group.cancel",
                    var,
                    decision,
                    cancelled,
                    Some(capacity),
                );
                Ok(Some(Value::Int(cancelled as i64)))
            }
            "channel_new" => {
                expect_arity(name, args, 1)?;
                let capacity = self.eval_expr(&args[0], env)?.as_i64()?;
                let capacity = usize::try_from(capacity)
                    .ok()
                    .filter(|value| *value > 0)
                    .ok_or_else(|| {
                        trap(
                            "channel_capacity",
                            "channel capacity must be greater than zero",
                        )
                    })?;
                self.record_concurrency("channel.new", "", "open", 0, Some(capacity));
                Ok(Some(Value::Channel {
                    capacity,
                    values: Vec::new(),
                    closed: false,
                    readable: std::rc::Rc::new(std::cell::Cell::new(false)),
                    writable: std::rc::Rc::new(std::cell::Cell::new(true)),
                }))
            }
            "channel_send" => {
                expect_arity(name, args, 2)?;
                let value = self.eval_expr(&args[1], env)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "channel_target",
                        "channel_send expects a channel variable",
                    ));
                };
                let (decision, count, capacity) = match env.get_mut(var) {
                    Some(Value::Channel {
                        capacity,
                        values,
                        closed,
                        readable,
                        writable,
                    }) => {
                        if *closed {
                            writable.set(false);
                            ("closed", values.len(), *capacity)
                        } else if values.len() >= *capacity {
                            writable.set(false);
                            ("capacity_exhausted", values.len(), *capacity)
                        } else {
                            values.push(value);
                            readable.set(true);
                            writable.set(values.len() < *capacity);
                            ("accepted", values.len(), *capacity)
                        }
                    }
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("channel_send target '{var}' is not a channel"),
                        ));
                    }
                    None => {
                        return Err(trap("unknown_symbol", format!("unknown channel '{var}'")));
                    }
                };
                self.record_concurrency("channel.send", var, decision, count, Some(capacity));
                Ok(Some(Value::Bool(decision == "accepted")))
            }
            "channel_recv" => {
                expect_arity(name, args, 1)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "channel_target",
                        "channel_recv expects a channel variable",
                    ));
                };
                let (value, decision, count, capacity) = match env.get_mut(var) {
                    Some(Value::Channel {
                        values,
                        capacity,
                        closed,
                        readable,
                        writable,
                    }) if !values.is_empty() => {
                        let value = Value::Variant {
                            enum_name: "Option".to_string(),
                            variant: "Some".to_string(),
                            value: Some(Box::new(values.remove(0))),
                        };
                        readable.set(!values.is_empty() || *closed);
                        writable.set(!*closed && values.len() < *capacity);
                        (value, "received", values.len(), *capacity)
                    }
                    Some(Value::Channel {
                        values, capacity, ..
                    }) => (
                        Value::Variant {
                            enum_name: "Option".to_string(),
                            variant: "None".to_string(),
                            value: None,
                        },
                        "empty",
                        values.len(),
                        *capacity,
                    ),
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("channel_recv target '{var}' is not a channel"),
                        ));
                    }
                    None => {
                        return Err(trap("unknown_symbol", format!("unknown channel '{var}'")));
                    }
                };
                self.record_concurrency("channel.recv", var, decision, count, Some(capacity));
                Ok(Some(value))
            }
            "channel_close" => {
                expect_arity(name, args, 1)?;
                let Expr::Var(var) = &args[0] else {
                    return Err(trap(
                        "channel_target",
                        "channel_close expects a channel variable",
                    ));
                };
                let (decision, count, capacity) = match env.get_mut(var) {
                    Some(Value::Channel {
                        closed,
                        values,
                        capacity,
                        readable,
                        writable,
                    }) => {
                        let decision = if *closed { "already_closed" } else { "closed" };
                        *closed = true;
                        readable.set(true);
                        writable.set(false);
                        (decision, values.len(), *capacity)
                    }
                    Some(_) => {
                        return Err(trap(
                            "type_error",
                            format!("channel_close target '{var}' is not a channel"),
                        ));
                    }
                    None => {
                        return Err(trap("unknown_symbol", format!("unknown channel '{var}'")));
                    }
                };
                self.record_concurrency("channel.close", var, decision, count, Some(capacity));
                Ok(Some(Value::Void))
            }
            _ => Ok(None),
        }
    }
}
