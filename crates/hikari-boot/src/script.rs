//! Rhai: `when` conditions and `run_script` steps.
//!
//! Scripts are sandboxed: Rhai has no file, network or process access, and
//! each run is limited in time and size. A script reads the same variables
//! as conditions and templates (`hour`, `on_battery`, `name`, …) and lines
//! up steps with `speak("…")`, `show("…")`, `command("…")` and the like,
//! which run in order once the script has finished.

use crate::sequence::{ANIMATIONS, CHECKS, SOUNDS, Sound, Step, StepKind, TEXT_STYLES};
use crate::vars::{VARIABLES, Value, Vars};
use rhai::{Dynamic, Engine, EvalAltResult, Position, Scope};
use std::sync::{Arc, Mutex};

/// Operations a condition or script may take before it is stopped.
const MAX_OPERATIONS: u64 = 200_000;

fn engine() -> Engine {
    let mut e = Engine::new();
    e.set_strict_variables(true);
    e.set_max_operations(MAX_OPERATIONS);
    e.set_max_call_levels(32);
    e.set_max_expr_depths(64, 32);
    e.set_max_string_size(10_000);
    e.set_max_array_size(1_000);
    e.set_max_map_size(200);
    e.disable_symbol("eval");
    e.on_print(|_| {});
    e.on_debug(|_, _, _| {});
    e
}

/// A scope holding every variable, with `vars` where known.
fn scope(vars: Option<&Vars>) -> Scope<'static> {
    let mut s = Scope::new();
    for v in VARIABLES.iter() {
        let value = vars.and_then(|x| x.get(v.name)).unwrap_or(&v.example);
        let d: Dynamic = match value {
            Value::Bool(b) => (*b).into(),
            Value::Int(i) => (*i).into(),
            Value::Text(t) => t.clone().into(),
        };
        s.push_constant(v.name, d);
    }
    s
}

fn describe(e: &EvalAltResult) -> String {
    let text = e.to_string();
    // Rhai appends " (line 1, position 5)"; the line is reported separately.
    match text.rfind(" (line ") {
        Some(i) => text[..i].to_string(),
        None => text,
    }
}

/// Check that `expr` is a condition using known variables.
pub fn check_condition(expr: &str) -> Result<(), String> {
    let e = engine();
    e.compile_expression_with_scope(&scope(None), expr).map_err(|err| {
        let msg = err.to_string();
        let msg = match msg.find(" (line ") {
            Some(i) => msg[..i].to_string(),
            None => msg,
        };
        // "Undefined variable: batery" → which variable was probably meant.
        match msg.strip_prefix("Undefined variable: ") {
            Some(name) => {
                let hint = crate::sequence::did_you_mean(name, VARIABLES.iter().map(|v| v.name))
                    .map(|m| format!(" (did you mean `{m}`?)"))
                    .unwrap_or_else(|| "; see `hikari boot --variables`".into());
                format!("there is no variable `{name}`{hint}")
            }
            None => msg,
        }
    })?;
    // It must come out true or false with the example values.
    match e.eval_expression_with_scope::<Dynamic>(&mut scope(None), expr) {
        Ok(d) if d.is_bool() => Ok(()),
        Ok(d) => Err(format!("this gives {} rather than true or false", d.type_name())),
        Err(err) => Err(describe(&err)),
    }
}

/// Work out a condition.
pub fn eval_condition(expr: &str, vars: &Vars) -> Result<bool, String> {
    engine().eval_expression_with_scope::<bool>(&mut scope(Some(vars)), expr).map_err(|e| describe(&e))
}

/// Steps a script has lined up.
type Lined = Arc<Mutex<Vec<StepKind>>>;

fn add(lined: &Lined, s: StepKind) {
    lined.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(s);
}

fn script_engine(lined: &Lined) -> Engine {
    let mut e = engine();
    let bad = |what: &str, v: &str, options: &[&str]| -> Box<EvalAltResult> {
        format!("unknown {what} \"{v}\"; use one of {}", options.join(", ")).into()
    };
    let l = lined.clone();
    e.register_fn("speak", move |text: &str| add(&l, StepKind::Speak { text: text.into(), wait: true }));
    let l = lined.clone();
    e.register_fn("show", move |text: &str| {
        add(&l, StepKind::ShowText { text: text.into(), style: "title".into(), seconds: None, typewriter: None });
    });
    let l = lined.clone();
    e.register_fn("show", move |text: &str, style: &str| -> Result<(), Box<EvalAltResult>> {
        if !TEXT_STYLES.contains(&style) {
            return Err(bad("text style", style, TEXT_STYLES));
        }
        add(&l, StepKind::ShowText { text: text.into(), style: style.into(), seconds: None, typewriter: None });
        Ok(())
    });
    let l = lined.clone();
    e.register_fn("typewriter", move |text: &str| {
        add(&l, StepKind::ShowText { text: text.into(), style: "line".into(), seconds: None, typewriter: Some(40.0) });
    });
    let l = lined.clone();
    e.register_fn("command", move |words: &str| add(&l, StepKind::RunCommand { say: words.into(), speak: false }));
    let l = lined.clone();
    e.register_fn("wait", move |seconds: f64| add(&l, StepKind::Wait { seconds: seconds.clamp(0.0, 600.0) }));
    let l = lined.clone();
    e.register_fn("wait", move |seconds: i64| add(&l, StepKind::Wait { seconds: (seconds as f64).clamp(0.0, 600.0) }));
    let l = lined.clone();
    e.register_fn("sound", move |name: &str| -> Result<(), Box<EvalAltResult>> {
        if !SOUNDS.contains(&name) {
            return Err(bad("sound", name, SOUNDS));
        }
        add(&l, StepKind::PlaySound { sound: Sound::Named(name.into()) });
        Ok(())
    });
    let anims: Vec<&'static str> = ANIMATIONS.iter().map(|(n, _)| *n).collect();
    let l = lined.clone();
    e.register_fn("animation", move |name: &str, seconds: f64| -> Result<(), Box<EvalAltResult>> {
        if !anims.contains(&name) {
            return Err(bad("animation", name, &anims));
        }
        add(&l, StepKind::PlayAnimation { name: name.into(), seconds: seconds.clamp(0.0, 600.0) });
        Ok(())
    });
    let l = lined.clone();
    e.register_fn("reveal", move |widget: &str| {
        add(
            &l,
            StepKind::RevealWidget {
                widget: widget.into(),
                place: "center".into(),
                transition: "fade".into(),
                seconds: None,
            },
        );
    });
    let checks: Vec<&'static str> = CHECKS.iter().map(|(n, _)| *n).collect();
    let l = lined.clone();
    e.register_fn("check", move |name: &str| -> Result<(), Box<EvalAltResult>> {
        if !checks.contains(&name) {
            return Err(bad("check", name, &checks));
        }
        add(&l, StepKind::RunCheck { check: name.into(), label: None });
        Ok(())
    });
    e
}

fn position_line(p: Position) -> usize {
    p.line().unwrap_or(0)
}

/// Check that a script compiles; on failure, the line (from 1) and why.
pub fn compile(code: &str) -> Result<(), (usize, String)> {
    let lined = Lined::default();
    script_engine(&lined).compile_with_scope(&scope(None), code).map(|_| ()).map_err(|e| {
        let msg = e.to_string();
        let msg = match msg.find(" (line ") {
            Some(i) => msg[..i].to_string(),
            None => msg,
        };
        (position_line(e.position()), msg)
    })
}

/// Run a script; the steps it lined up, in order.
pub fn run(code: &str, vars: &Vars) -> Result<Vec<Step>, String> {
    let lined = Lined::default();
    let e = script_engine(&lined);
    e.run_with_scope(&mut scope(Some(vars)), code).map_err(|err| {
        let line = position_line(err.position());
        if line > 0 { format!("line {line}: {}", describe(&err)) } else { describe(&err) }
    })?;
    let steps = std::mem::take(&mut *lined.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    Ok(steps.into_iter().map(|kind| Step { line: 0, monitors: None, kind }).collect())
}
