// SPDX-FileCopyrightText: 2026 robot-rust contributors
// SPDX-License-Identifier: AGPL-3.0-only

//! Execution and reporting for structured Robot statements.
use super::*;
use crate::model::{Control, ControlKind, TryBranch};
use crate::output::ControlResult;

type Outcome = Result<(), Stop>;

fn failed_status(e: &Failure) -> Status {
    if e.kind == FailureKind::Skip {
        Status::Skip
    } else {
        Status::Fail
    }
}

impl Runner {
    fn finish_control(&mut self, mut result: ControlResult, outcome: &Outcome) {
        result.body = self.recording.pop().unwrap_or_default();
        if let Err(Stop::Failed(e)) = outcome {
            result.status = failed_status(e);
            result.message = e.message.clone();
            if result.body.is_empty() {
                result.body.push(Item::Message(now_message(
                    if e.kind == FailureKind::Skip {
                        "SKIP"
                    } else {
                        "FAIL"
                    },
                    e.message.clone(),
                )));
            }
        }
        result.timing.stop();
        if let Some(body) = self.recording.last_mut() {
            body.push(Item::Control(result))
        }
    }

    // Resolve the owner and display name, but never execute unselected calls,
    // interpolate their arguments or instantiate a library.
    pub(super) fn not_run(&mut self, steps: &[Step], frame: &Frame) {
        for step in steps {
            let item = match step {
                Step::Call(call) => {
                    let resolved = self.resolve(&call.name, frame).ok();
                    let mut name = call.name.clone();
                    let mut source_name = None;
                    let mut doc = None;
                    let mut tags = vec![];
                    let mut timeout = None;
                    if let Some(r) = &resolved {
                        if r.embedded.is_some() {
                            source_name = Some(r.declared_name())
                        } else if !r.bdd {
                            name = r.declared_name()
                        }
                        if let Target::User { keywords, index } = &r.target {
                            let k = &keywords.file.keywords[*index];
                            doc = k.documentation.as_deref().map(short_doc);
                            tags = k.tags.clone();
                            timeout = k.timeout.clone();
                        }
                    }
                    Item::Keyword(KeywordResult {
                        name,
                        owner: resolved.and_then(|r| r.owner()),
                        source_name,
                        kind: None,
                        assign: call.assign.clone(),
                        args: call.args.clone(),
                        doc,
                        tags,
                        timeout,
                        body: vec![],
                        status: Status::NotRun,
                        message: String::new(),
                        timing: Timing::start(),
                    })
                }
                Step::Return { values, .. } => Item::Return(ReturnResult {
                    values: values.clone(),
                    timing: Timing::start(),
                    status: Status::NotRun,
                }),
                Step::Control(control) => {
                    let mut result = control_record(control);
                    result.status = Status::NotRun;
                    self.recording.push(vec![]);
                    if let ControlKind::Try(branches) = &control.kind {
                        for branch in branches {
                            self.skip_branch(branch, frame);
                        }
                    } else if matches!(control.kind, ControlKind::While { .. }) {
                        self.skip_iteration(&control.body, frame);
                    } else {
                        self.not_run(&control.body, frame)
                    }
                    self.finish_control(result, &Ok(()));
                    continue;
                }
                Step::If { branches, .. } => {
                    let mut arms = Vec::new();
                    for b in branches {
                        self.recording.push(vec![]);
                        self.not_run(&b.body, frame);
                        arms.push(BranchResult {
                            kind: match b.kind {
                                BranchKind::If => "IF",
                                BranchKind::ElseIf => "ELSE IF",
                                BranchKind::Else => "ELSE",
                            },
                            condition: b.condition.clone(),
                            body: self.recording.pop().unwrap_or_default(),
                            status: Status::NotRun,
                            message: String::new(),
                            timing: Timing::start(),
                        });
                    }
                    Item::If(IfResult {
                        branches: arms,
                        status: Status::NotRun,
                        message: String::new(),
                        timing: Timing::start(),
                    })
                }
                Step::For(f) => {
                    let (values, options) = f.arguments();
                    self.recording.push(vec![]);
                    self.not_run(&f.body, frame);
                    let iter = Iteration {
                        variables: f
                            .variables
                            .iter()
                            .map(|v| (v.clone(), String::new()))
                            .collect(),
                        body: self.recording.pop().unwrap_or_default(),
                        status: Status::NotRun,
                        message: String::new(),
                        timing: Timing::start(),
                    };
                    Item::For(ForResult {
                        flavor: if f.flavor.is_empty() {
                            "IN".into()
                        } else {
                            f.flavor.clone()
                        },
                        values,
                        options,
                        variables: f.variables.clone(),
                        iterations: vec![iter],
                        status: Status::NotRun,
                        message: String::new(),
                        timing: Timing::start(),
                    })
                }
                Step::Row { .. } | Step::Invalid { .. } => continue,
            };
            if let Some(body) = self.recording.last_mut() {
                body.push(item)
            }
        }
    }

    pub(super) fn run_control(&mut self, c: &Control, frame: &Frame, templated: bool) -> Outcome {
        let mut result = control_record(c);
        self.recording.push(vec![]);
        let outcome = match &c.kind {
            ControlKind::Break | ControlKind::Continue if self.options.dry_run => Ok(()),
            ControlKind::Break => Err(Stop::Break),
            ControlKind::Continue => Err(Stop::Continue),
            ControlKind::Var {
                name,
                values,
                scope,
                separator,
            } => self
                .run_var(name, values, scope.as_deref(), separator.as_deref(), frame)
                .map_err(Stop::Failed),
            ControlKind::While { .. } => self.run_while(c, frame, templated, &mut result),
            ControlKind::Try(branches) => self.run_try(branches, frame, templated),
            ControlKind::Group(_) => {
                if c.body.is_empty() {
                    Err(Failure::syntax("GROUP cannot be empty.").into())
                } else {
                    self.run_body(&c.body, frame, templated)
                }
            }
        };
        self.finish_control(result, &outcome);
        outcome
    }

    fn run_var(
        &mut self,
        name: &str,
        values: &[String],
        scope: Option<&str>,
        separator: Option<&str>,
        frame: &Frame,
    ) -> Result<(), Failure> {
        let (decor, raw) = bare_name(name)
            .ok_or_else(|| Failure::syntax(format!("Invalid variable name '{name}'.")))?;
        if self.options.dry_run {
            return Ok(());
        }
        let (raw, ty) = crate::convert::typed_name(raw);
        let fail = |e: String| Failure::fail(format!("Setting variable '{name}' failed: {e}"));
        let resolved = self.vars.replace_string(raw).map_err(fail)?;
        let scope = self
            .vars
            .replace_string(scope.unwrap_or("LOCAL"))
            .map_err(fail)?
            .to_ascii_uppercase();
        let mut cells = values.to_vec();
        if let Some(sep) = separator {
            cells.insert(0, format!("SEPARATOR={sep}"));
        }
        let value = self.definition_value(decor, &cells).map_err(fail)?;
        let value = crate::convert::variable(value, decor, ty, "Value").map_err(|e| {
            if e.starts_with("Unrecognized") {
                Failure::syntax(format!("Invalid variable '{name}': {e}"))
            } else {
                fail(e.trim_start_matches("ValueError: ").to_string())
            }
        })?;
        let text = value.assignment_text();
        self.store_variable(&scope, &resolved, value, frame)?;
        self.log("INFO", format!("{decor}{{{resolved}}} = {text}"));
        Ok(())
    }

    fn skip_iteration(&mut self, steps: &[Step], frame: &Frame) {
        let mut iter = ControlResult::new("iter");
        iter.status = Status::NotRun;
        self.recording.push(vec![]);
        self.not_run(steps, frame);
        self.finish_control(iter, &Ok(()));
    }

    fn run_while(
        &mut self,
        c: &Control,
        frame: &Frame,
        templated: bool,
        result: &mut ControlResult,
    ) -> Outcome {
        let ControlKind::While {
            condition,
            limit,
            on_limit,
            on_limit_message,
        } = &c.kind
        else {
            unreachable!()
        };
        if let Some(Step::Invalid { message, .. }) = c
            .body
            .first()
            .filter(|s| matches!(s,Step::Invalid{line,..} if *line==c.line))
        {
            return Err(Failure::syntax(message).into());
        }
        if c.body.is_empty() {
            return Err(Failure::syntax("WHILE loop cannot be empty.").into());
        }
        let dry = self.options.dry_run;
        let resolve = |value: &Option<String>, default: &str| {
            if dry {
                Ok(default.to_string())
            } else {
                self.vars
                    .replace_string(value.as_deref().unwrap_or(default))
                    .map_err(Failure::fail)
            }
        };
        let raw = resolve(limit, "10000")?;
        let action = resolve(on_limit, "FAIL")?.to_ascii_uppercase();
        if !matches!(action.as_str(), "PASS" | "FAIL") {
            return Err(Failure::syntax(format!("Invalid WHILE loop 'on_limit': Value '{action}' is not accepted. Valid values are 'PASS' and 'FAIL'.")).into());
        }
        let custom = resolve(on_limit_message, "")?;
        let normalized = normalize(&raw);
        let number = normalized
            .strip_suffix("times")
            .or_else(|| normalized.strip_suffix('x'))
            .unwrap_or(&normalized);
        let (count, duration, label) = if let Ok(limit) = number.parse::<i64>() {
            if limit <= 0 {
                return Err(Failure::syntax(format!("Invalid WHILE loop limit: Iteration count must be a positive integer, got '{limit}'.")).into());
            }
            (limit as usize, None, format!("{limit} iterations"))
        } else if matches!(number, "none" | "") {
            return Err(
                Failure::syntax("Unbounded WHILE loops are disabled in robot-rust.").into(),
            );
        } else {
            let time = parse_time(&raw)
                .map_err(|e| Failure::syntax(format!("Invalid WHILE loop limit: {e}")))?;
            (usize::MAX, Some(time), format_time(time))
        };
        let start = Instant::now();
        for i in 0usize.. {
            self.check_deadline()?;
            if !dry {
                if let Some(test) = condition {
                    if !expr::calculate(test, &self.vars)
                        .map_err(|e| Failure::syntax(format!("Invalid WHILE loop condition: {e}")))?
                        .truthy()
                    {
                        if i == 0 {
                            result.status = Status::NotRun;
                            self.skip_iteration(&c.body, frame);
                        }
                        return Ok(());
                    }
                }
                if i >= count || duration.is_some_and(|d| start.elapsed() >= d) {
                    let msg = if custom.is_empty() {
                        format!("WHILE loop was aborted because it did not finish within the limit of {label}. Use the 'limit' argument to increase or remove the limit if needed.")
                    } else {
                        custom
                    };
                    if action == "PASS" {
                        self.log("INFO", msg);
                        return Ok(());
                    }
                    self.log("FAIL", msg.clone());
                    return Err(Failure::fail(msg).into());
                }
                if i >= 100_000 {
                    return Err(Failure::syntax(
                        "WHILE loop exceeded robot-rust safety limit of 100000 iterations.",
                    )
                    .into());
                }
            }
            let iter = ControlResult::new("iter");
            self.recording.push(vec![]);
            let outcome = self.run_body(&c.body, frame, templated);
            self.finish_control(iter, &outcome);
            match outcome {
                Ok(()) | Err(Stop::Continue) if !dry && self.pass_message.is_none() => continue,
                Err(Stop::Break) => return Ok(()),
                _ => return outcome,
            }
        }
        unreachable!()
    }

    fn skip_branch(&mut self, b: &TryBranch, frame: &Frame) {
        let mut branch = branch_record(b);
        branch.status = Status::NotRun;
        self.recording.push(vec![]);
        self.not_run(&b.body, frame);
        self.finish_control(branch, &Ok(()));
    }

    fn catches(&self, b: &TryBranch, e: &Failure) -> Result<bool, Failure> {
        if !e.ignorable() {
            return Ok(false);
        }
        let mode = self
            .vars
            .replace_string(b.pattern_type.as_deref().unwrap_or("LITERAL"))
            .map_err(Failure::fail)?
            .to_ascii_uppercase();
        for pattern in &b.patterns {
            let pattern = self.vars.replace_string(pattern).map_err(Failure::fail)?;
            if deferred::matches_error(&e.message, &pattern, &mode)? {
                return Ok(true);
            }
        }
        Ok(b.patterns.is_empty())
    }

    fn run_try(&mut self, branches: &[TryBranch], frame: &Frame, templated: bool) -> Outcome {
        let validation = if templated {
            Err(Failure::syntax("TRY does not support templates."))
        } else {
            validate_try(branches)
        };
        if let Err(error) = validation {
            for b in branches {
                if b.kind == "TRY" {
                    let branch = branch_record(b);
                    self.recording.push(vec![]);
                    self.log("FAIL", error.message.clone());
                    self.not_run(&b.body, frame);
                    self.finish_control(
                        branch,
                        &Err(Stop::Failed(Failure::syntax(&error.message))),
                    );
                } else {
                    self.skip_branch(b, frame)
                }
            }
            return Err(error.into());
        }
        let mut outcome = Ok(());
        let mut success = false;
        let mut handled = false;
        let mut dry_errors = vec![];
        for b in branches {
            let run = if self.options.dry_run {
                true
            } else {
                match b.kind {
                    "TRY" | "FINALLY" => true,
                    "ELSE" => success,
                    _ if handled => false,
                    _ => match &outcome {
                        Err(Stop::Failed(e)) => match self.catches(b, e) {
                            Ok(matched) => matched,
                            Err(e) => {
                                outcome = Err(e.into());
                                handled = true;
                                false
                            }
                        },
                        _ => false,
                    },
                }
            };
            if !run {
                self.skip_branch(b, frame);
                continue;
            }
            if b.kind == "EXCEPT" {
                handled = true;
                if let (Some(assign), Err(Stop::Failed(e))) = (&b.assign, &outcome) {
                    if let Some(('$', name)) = bare_name(assign) {
                        self.vars.set_local(name, Value::str(&e.message));
                    }
                }
            }
            let branch = branch_record(b);
            self.recording.push(vec![]);
            let previous = if b.kind == "FINALLY" {
                self.pass_message.take()
            } else {
                None
            };
            let mut branch_outcome = self.run_body(&b.body, frame, templated);
            if b.kind == "FINALLY" {
                if self.pass_message.is_none() {
                    self.pass_message = previous;
                }
                let blocked = match &branch_outcome {
                    Err(Stop::Break) => Some("BREAK"),
                    Err(Stop::Continue) => Some("CONTINUE"),
                    Err(Stop::Return(_)) => Some("RETURN"),
                    _ => None,
                };
                if let Some(name) = blocked {
                    branch_outcome = Err(Failure::syntax(format!(
                        "{name} cannot be used in FINALLY branch."
                    ))
                    .into())
                }
            }
            self.finish_control(branch, &branch_outcome);
            if self.options.dry_run {
                if let Err(Stop::Failed(e)) = branch_outcome {
                    dry_errors.push(e)
                }
                continue;
            }
            if b.kind == "TRY" {
                success = branch_outcome.is_ok() && self.pass_message.is_none()
            }
            if b.kind == "FINALLY"
                && (branch_outcome.is_ok()
                    || matches!(&outcome,Err(Stop::Failed(e)) if !e.ignorable()))
            {
                continue;
            }
            outcome = branch_outcome;
        }
        if let Some(e) = combine(dry_errors) {
            return Err(e.into());
        }
        outcome
    }
}

fn validate_try(branches: &[TryBranch]) -> Result<(), Failure> {
    let (mut except, mut other, mut finally, mut catch_all) = (false, false, false, false);
    for b in branches {
        if b.body.is_empty() {
            return Err(Failure::syntax(format!(
                "{} branch cannot be empty.",
                b.kind
            )));
        }
        if finally {
            return Err(Failure::syntax(format!(
                "{} not allowed after FINALLY.",
                b.kind
            )));
        }
        if b.kind != "EXCEPT" && (!b.patterns.is_empty() || b.pattern_type.is_some()) {
            return Err(Failure::syntax(format!(
                "{} does not accept arguments.",
                b.kind
            )));
        }
        match b.kind {
            "EXCEPT" => {
                if other {
                    return Err(Failure::syntax("EXCEPT not allowed after ELSE."));
                }
                if catch_all {
                    return Err(Failure::syntax("EXCEPT without patterns must be last."));
                }
                if b.assign
                    .as_deref()
                    .is_some_and(|a| !matches!(bare_name(a), Some(('$', _))))
                {
                    return Err(Failure::syntax("EXCEPT AS requires a scalar variable."));
                }
                except = true;
                catch_all = b.patterns.is_empty();
            }
            "ELSE" if other => return Err(Failure::syntax("Only one ELSE allowed.")),
            "ELSE" if !except => return Err(Failure::syntax("ELSE not allowed without EXCEPT.")),
            "ELSE" => other = true,
            "FINALLY" => finally = true,
            _ => {}
        }
    }
    if !except && !finally {
        return Err(Failure::syntax(
            "TRY structure must have EXCEPT or FINALLY branch.",
        ));
    }
    Ok(())
}

fn branch_record(b: &TryBranch) -> ControlResult {
    let mut r = ControlResult::new("branch");
    r.attr("type", Some(b.kind));
    r.attr("pattern_type", b.pattern_type.as_deref());
    r.attr("assign", b.assign.as_deref());
    r.patterns = b.patterns.clone();
    r
}

fn control_record(c: &Control) -> ControlResult {
    match &c.kind {
        ControlKind::Var {
            name,
            values,
            scope,
            separator,
        } => {
            let mut r = ControlResult::new("variable");
            r.attr("name", Some(name));
            r.attr("scope", scope.as_deref());
            r.attr("separator", separator.as_deref());
            r.values = values.clone();
            r
        }
        ControlKind::While {
            condition,
            limit,
            on_limit,
            on_limit_message,
        } => {
            let mut r = ControlResult::new("while");
            r.attr("condition", condition.as_deref());
            r.attr("limit", limit.as_deref());
            r.attr("on_limit", on_limit.as_deref());
            r.attr("on_limit_message", on_limit_message.as_deref());
            r
        }
        ControlKind::Group(name) => {
            let mut r = ControlResult::new("group");
            r.attr("name", name.as_deref());
            r
        }
        ControlKind::Break => ControlResult::new("break"),
        ControlKind::Continue => ControlResult::new("continue"),
        ControlKind::Try(_) => ControlResult::new("try"),
    }
}

impl Runner {
    pub(super) fn for_rounds(&mut self, f: &ForLoop) -> Result<Vec<Vec<(String, Value)>>, Failure> {
        let vars = &f.variables;
        let (cells, options) = f.arguments();
        let option = |key: &str, default: &str| {
            self.vars
                .replace_string(options.get(key).map_or(default, String::as_str))
                .map_err(Failure::fail)
        };
        let width = vars.len();
        let bind = |row: Vec<Value>| {
            if width == 1 && row.len() != 1 {
                vec![(vars[0].clone(), Value::Tuple(row))]
            } else {
                vars.iter().cloned().zip(row).collect()
            }
        };
        let enumerate = f.flavor == "IN ENUMERATE";
        let start = option("start", "0")?;
        let mut index = start.trim().parse::<i64>().map_err(|_| {
            Failure::fail(format!(
                "Invalid FOR IN ENUMERATE start value: Value must be an integer, got '{start}'."
            ))
        })?;
        let mut counted = |mut row: Vec<Value>| -> Result<_, Failure> {
            if enumerate {
                row.insert(0, Value::Int(index));
                index = index
                    .checked_add(1)
                    .ok_or_else(|| Failure::fail("FOR IN ENUMERATE index overflow."))?;
            }
            Ok(bind(row))
        };
        if cells
            .iter()
            .any(|c| c.starts_with('&') && crate::vars::is_collection_reference(c))
        {
            if !matches!(f.flavor.as_str(), "IN" | "IN ENUMERATE") {
                return Err(Failure::syntax(format!(
                    "FOR {} loops do not support iterating over dictionaries.",
                    f.flavor
                )));
            }
            if width > 2 + usize::from(enumerate) {
                return Err(Failure::syntax(format!("Number of FOR {} loop variables must be {} when iterating over dictionaries, got {width}.",if enumerate{"IN ENUMERATE "}else{""},if enumerate{"1-3"}else{"1 or 2"}).replace("FOR  loop","FOR loop")));
            }
            let dict = self
                .dict_value(&cells)
                .map_err(Failure::syntax)?
                .into_entries()
                .ok_or_else(|| Failure::syntax("Expected a dictionary."))?;
            return dict
                .into_iter()
                .map(|(k, v)| {
                    let pair = vec![k, v];
                    counted(if enumerate && width == 2 {
                        vec![Value::Tuple(pair)]
                    } else {
                        pair
                    })
                })
                .collect();
        }
        let mut values = self
            .vars
            .replace_args(&cells)
            .map_err(Failure::fail)?
            .into_iter()
            .map(|a| match a {
                Arg::Positional(v) => Ok(v),
                _ => Err(Failure::syntax("Unexpected dictionary argument.")),
            })
            .collect::<Result<Vec<_>, _>>()?;
        if f.flavor == "IN ZIP" {
            let mode = option("mode", "SHORTEST")?;
            let fill = options
                .get("fill")
                .map(|s| self.vars.replace_scalar(s))
                .transpose()
                .map_err(Failure::fail)?
                .unwrap_or(Value::None);
            let lists = values
                .iter()
                .enumerate()
                .map(|(i, v)| match v {
                    Value::List(items) | Value::Tuple(items) => Ok(items),
                    _ => Err(Failure::fail(format!(
                        "FOR IN ZIP items must be list-like, but item {} is {}.",
                        i + 1,
                        crate::builtin::type_name(v)
                    ))),
                })
                .collect::<Result<Vec<_>, _>>()?;
            if width != 1 && width != lists.len() {
                return Err(wrong_count(width, lists.len(), false));
            }
            let min = lists.iter().map(|x| x.len()).min().unwrap_or(0);
            let max = lists.iter().map(|x| x.len()).max().unwrap_or(0);
            let limit=match mode.to_ascii_uppercase().as_str() {
                "STRICT"|"SHORTEST"=>{
                    if min!=max{
                        let mut lengths=lists.iter().map(|x|x.len().to_string()).collect::<Vec<_>>();
                        let last=lengths.pop().unwrap_or_default();
                        let error=format!("FOR IN ZIP items must have equal lengths in the STRICT mode, but lengths are {} and {last}.",lengths.join(", "));
                        if mode.eq_ignore_ascii_case("STRICT"){return Err(Failure::fail(error))}
                        if !options.contains_key("mode") {
                            let message=format!("FOR IN ZIP default mode will be changed from SHORTEST to STRICT in Robot Framework 8.0. Use 'mode=SHORTEST' to keep using the SHORTEST mode. If the mode is not changed, execution will fail like this in the future: {error}");
                            self.errors.push(now_message("WARN",message));
                        }
                    }
                    min
                }
                "LONGEST"=>max,
                _=>return Err(Failure::fail(format!("Invalid FOR IN ZIP mode: Value '{mode}' is not accepted. Valid values are 'STRICT', 'SHORTEST' and 'LONGEST'.")))
            };
            return Ok((0..limit)
                .map(|i| {
                    bind(
                        lists
                            .iter()
                            .map(|items| items.get(i).unwrap_or(&fill).clone())
                            .collect(),
                    )
                })
                .collect());
        }
        if f.flavor == "IN RANGE" {
            let nums = values
                .iter()
                .map(|v| {
                    let s = v.to_robot_string();
                    match expr::calculate(&s, &self.vars) {
                        Ok(Value::Int(i)) => Ok(i),
                        _ => Err(Failure::fail(format!(
                            "Invalid FOR IN RANGE argument '{s}'."
                        ))),
                    }
                })
                .collect::<Result<Vec<_>, _>>()?;
            let (mut n,end,step)=match nums.as_slice(){
                [end]=>(0,*end,1),[start,end]=>(*start,*end,1),[start,end,step] if *step!=0=>(*start,*end,*step),
                [_,_,_]=>return Err(Failure::fail("Converting FOR IN RANGE values failed: ValueError: range() arg 3 must not be zero.")),
                _=>return Err(Failure::syntax(format!("FOR IN RANGE expected 1-3 values, got {}.",nums.len())))
            };
            values.clear();
            while step > 0 && n < end || step < 0 && n > end {
                if values.len() >= 1_000_000 {
                    return Err(Failure::fail(
                        "FOR IN RANGE exceeds the safety limit of 1000000 values.",
                    ));
                }
                values.push(Value::Int(n));
                let Some(next) = n.checked_add(step) else {
                    break;
                };
                n = next;
            }
        }
        let per_round = (width - usize::from(enumerate)).max(1);
        if values.len() % per_round != 0 {
            return Err(wrong_count(per_round, values.len(), enumerate));
        }
        values
            .chunks(per_round)
            .map(|v| counted(v.to_vec()))
            .collect()
    }
}

fn wrong_count(width: usize, count: usize, enumerate: bool) -> Failure {
    let (kind, suffix) = if enumerate {
        (" IN ENUMERATE", " (excluding the index)")
    } else {
        ("", "")
    };
    let plural = if count == 1 { "" } else { "s" };
    Failure::fail(format!("Number of FOR{kind} loop values should be multiple of its variables{suffix}. Got {width} variables but {count} value{plural}."))
}
