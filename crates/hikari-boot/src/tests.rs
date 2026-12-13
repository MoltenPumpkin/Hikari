use crate::sequence::{Context, Monitors, Severity, Sound, StepKind, check, did_you_mean, walk};
use crate::vars::{Value, Vars};
use crate::{EXAMPLES, script, template};
use std::path::PathBuf;

const WIDGETS: &[&str] = &["clock", "cpu", "memory", "orb"];

fn cx() -> Context<'static> {
    Context { file: "boot.toml".into(), dir: PathBuf::from("/nonexistent"), widgets: WIDGETS }
}

fn errors(text: &str) -> Vec<String> {
    check(text, &cx()).problems.iter().filter(|p| p.severity == Severity::Error).map(ToString::to_string).collect()
}

fn warnings(text: &str) -> Vec<String> {
    check(text, &cx()).problems.iter().filter(|p| p.severity == Severity::Warning).map(ToString::to_string).collect()
}

#[test]
fn every_built_in_sequence_is_clean() {
    for (name, text) in EXAMPLES {
        let checked = check(text, &Context { widgets: &["cpu", "memory", "clock"], ..cx() });
        assert!(checked.problems.is_empty(), "{name}: {:?}", checked.problems);
        let seq = checked.sequence.unwrap();
        assert!(!seq.name.is_empty() && !seq.description.is_empty(), "{name}");
        let mut all = Vec::new();
        walk(&seq.steps, &mut all);
        assert!(all.len() >= 3, "{name} is too short");
    }
}

#[test]
fn reads_steps_in_order_with_their_lines() {
    let text = r#"name = "Test"

[[step]]
type = "play_animation"
name = "rings"
duration = 1.5
monitors = "all"

[[step]]
type = "speak"
text = "{greeting}, {name}."
monitors = ["voice", "left"]

[[step]]
type = "typewriter"
text = "ONLINE"
speed = 30
"#;
    let c = check(text, &cx());
    assert!(c.ok(), "{:?}", c.problems);
    let steps = c.sequence.unwrap().steps;
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[0].line, 3);
    assert_eq!(steps[0].kind, StepKind::PlayAnimation { name: "rings".into(), seconds: 1.5 });
    assert_eq!(steps[0].monitors, Some(Monitors::All));
    assert_eq!(steps[1].line, 9);
    assert_eq!(steps[1].monitors, Some(Monitors::Some(vec!["voice".into(), "left".into()])));
    assert_eq!(steps[2].line, 14);
    assert!(matches!(steps[2].kind, StepKind::ShowText { typewriter: Some(s), .. } if s == 30.0));
    assert_eq!(steps[2].kind.type_name(), "typewriter");
}

#[test]
fn mistakes_are_reported_at_their_line() {
    let text = "[[step]]\ntype = \"wait\"\nseconds = 1\n\n[[step]]\ntype = \"speek\"\ntext = \"hi\"\n";
    assert_eq!(
        errors(text),
        [
            "boot.toml:6: error: unknown step type \"speek\" (did you mean \"speak\"?); use one of play_animation, play_sound, speak, show_text, typewriter, reveal_widget, run_check, run_command, run_script, wait, if, parallel"
        ]
    );

    let e = errors("[[step]]\ntype = \"play_animation\"\nname = \"ringz\"\n");
    assert!(e[0].starts_with("boot.toml:1: error: unknown animation \"ringz\" (did you mean \"rings\"?)"), "{e:?}");

    let e = errors("[[step]]\ntype = \"wait\"\nseconds = 900\n");
    assert_eq!(e, ["boot.toml:1: error: `seconds` must be between 0 and 600 seconds"]);

    let e = errors("[[step]]\ntype = \"wait\"\n");
    assert_eq!(e, ["boot.toml:1: error: a wait step needs `seconds`"]);

    let e = errors("[[step]]\ntype = \"reveal_widget\"\nwidget = \"weather\"\n");
    assert!(e[0].contains("unknown widget \"weather\""), "{e:?}");

    let e = errors("[[step]]\nseconds = 2\n");
    assert!(e[0].starts_with("boot.toml:1: error: a step needs a type"), "{e:?}");
}

#[test]
fn toml_errors_and_unknown_fields_have_lines_too() {
    let e = errors("name = \"x\"\n\n[[step]]\ntype = \"wait\"\nsecnds = 2\n");
    assert_eq!(e.len(), 1);
    assert!(e[0].starts_with("boot.toml:5: error: unknown field `secnds`"), "{e:?}");

    let e = errors("name = \"x\n");
    assert!(e[0].starts_with("boot.toml:1: error:"), "{e:?}");

    let c = check("[[step]]\ntype = 3\n", &cx());
    assert!(c.sequence.is_none());
    assert_eq!(c.problems[0].line, 2);
}

#[test]
fn fields_another_type_uses_are_warned_about() {
    let w = warnings("[[step]]\ntype = \"wait\"\nseconds = 1\ntext = \"hello\"\n");
    assert_eq!(w, ["boot.toml:1: warning: `text` does nothing in a wait step; it is ignored"]);
    let w = warnings("[[step]]\ntype = \"speak\"\ntext = \"Hello {nmae}\"\n");
    assert!(w[0].contains("{nmae} is not a variable"), "{w:?}");
    assert_eq!(warnings(""), ["boot.toml: warning: there are no steps; add some with [[step]]"]);
}

#[test]
fn branches_and_parallel_steps_nest() {
    let text = r#"
[[step]]
type = "if"
when = "on_battery && battery_percent < 20"

  [[step.then]]
  type = "speak"
  text = "Low battery."

  [[step.else]]
  type = "parallel"

    [[step.else.steps]]
    type = "play_sound"
    sound = "boot"

    [[step.else.steps]]
    type = "run_check"
    check = "network"
    monitors = 2
"#;
    let c = check(text, &cx());
    assert!(c.ok(), "{:?}", c.problems);
    let steps = c.sequence.unwrap().steps;
    let StepKind::If { when, then, otherwise } = &steps[0].kind else { panic!() };
    assert_eq!(when, "on_battery && battery_percent < 20");
    assert_eq!(then[0].line, 6);
    let StepKind::Parallel { steps: inner } = &otherwise[0].kind else { panic!() };
    assert_eq!(inner[0].kind, StepKind::PlaySound { sound: Sound::Named("boot".into()) });
    assert_eq!(inner[1].monitors, Some(Monitors::Some(vec!["2".into()])));
    assert_eq!(inner[1].line, 17);
}

#[test]
fn conditions_are_checked_and_worked_out() {
    assert!(script::check_condition("time_of_day == \"morning\" && !weekend").is_ok());
    assert!(script::check_condition("monitor_count > 1 || network_up").is_ok());
    let e = script::check_condition("on_batery").unwrap_err();
    assert!(e.contains("no variable `on_batery` (did you mean `on_battery`?)"), "{e}");
    let e = script::check_condition("hour + 1").unwrap_err();
    assert!(e.contains("rather than true or false"), "{e}");
    assert!(errors("[[step]]\ntype = \"if\"\nwhen = \"hour >\"\n")[0].starts_with("boot.toml:1: error: `when`:"));

    let mut v = Vars::examples();
    v.set("on_battery", Value::Bool(true));
    v.set("battery_percent", Value::Int(12));
    assert_eq!(script::eval_condition("on_battery && battery_percent < 20", &v), Ok(true));
    v.set("battery_percent", Value::Int(80));
    assert_eq!(script::eval_condition("on_battery && battery_percent < 20", &v), Ok(false));
    v.set("day_of_week", Value::Text("friday".into()));
    assert_eq!(script::eval_condition("day_of_week == \"friday\"", &v), Ok(true));
}

#[test]
fn scripts_line_up_steps() {
    let code = r#"
if hour < 12 { speak(`Morning, ${name}`); } else { speak("Hello"); }
show("ONLINE", "subtitle");
for c in ["network", "disk"] { check(c); }
wait(1);
"#;
    let mut v = Vars::examples();
    v.set("hour", Value::Int(9));
    v.set("name", Value::Text("Ada".into()));
    let steps = script::run(code, &v).unwrap();
    let kinds: Vec<_> = steps.iter().map(|s| s.kind.clone()).collect();
    assert_eq!(
        kinds,
        [
            StepKind::Speak { text: "Morning, Ada".into(), wait: true },
            StepKind::ShowText { text: "ONLINE".into(), style: "subtitle".into(), seconds: None, typewriter: None },
            StepKind::RunCheck { check: "network".into(), label: None },
            StepKind::RunCheck { check: "disk".into(), label: None },
            StepKind::Wait { seconds: 1.0 },
        ]
    );

    let e = script::run("sound(\"boing\");", &v).unwrap_err();
    assert!(e.contains("unknown sound \"boing\""), "{e}");
    let e = script::run("loop { }", &v).unwrap_err();
    assert!(e.to_lowercase().contains("too many operations"), "{e}");
}

#[test]
fn script_errors_point_into_boot_toml() {
    let text = "[[step]]\ntype = \"run_script\"\ncode = '''\nspeak(\"hi\");\nspeak(nme);\n'''\n";
    let e = errors(text);
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(e[0].starts_with("boot.toml:5: error: script:"), "{e:?}");
    assert!(e[0].contains("nme"), "{e:?}");

    let e = errors("[[step]]\ntype = \"run_script\"\ncode = \"speak(1 +)\"\n");
    assert!(e[0].starts_with("boot.toml:3: error: script:"), "{e:?}");

    let e = errors("[[step]]\ntype = \"run_script\"\nfile = \"missing.rhai\"\n");
    assert!(e[0].contains("cannot read the script /nonexistent/missing.rhai"), "{e:?}");
}

#[test]
fn templates_fill_known_variables() {
    let mut v = Vars::examples();
    v.set("name", Value::Text("Ada".into()));
    v.set("battery_percent", Value::Int(64));
    assert_eq!(
        template::fill("{greeting}, {name}. Battery {battery.percent}%.", &v),
        "Good morning, Ada. Battery 64%."
    );
    assert_eq!(template::fill("{unknown} {{literal}}", &v), "{unknown} {literal}");
    v.set("name", Value::Text(String::new()));
    assert_eq!(template::fill("{greeting}, {name}.", &v), "Good morning.");
    assert_eq!(template::unknown("{name} {battery.percent} {nope}"), ["nope"]);
    assert!(template::unknown("{{not a variable}}").is_empty());
}

#[test]
fn typos_have_suggestions() {
    assert_eq!(did_you_mean("speek", ["speak", "wait"]), Some("speak"));
    assert_eq!(did_you_mean("xyzzy", ["speak", "wait"]), None);
    assert_eq!(crate::vars::greeting(20), "Good evening");
    assert_eq!(crate::vars::time_of_day(2), "night");
}
