use super::*;
use sheetproof_core::engine::{Role, ScanControl};
use std::path::Path;

fn policy() -> Policy {
    Policy::parse(include_bytes!("../../../fixtures/policies/t01.json")).unwrap()
}

fn inputs() -> (SelectedInput, SelectedInput) {
    let ctl = ScanControl::default();
    (
        SelectedInput::open(
            Path::new("../../fixtures/synthetic/m0-02-source.xlsx"),
            Role::Source,
            &ctl,
        )
        .unwrap(),
        SelectedInput::open(
            Path::new("../../fixtures/synthetic/m3-05-exact.xlsx"),
            Role::Published,
            &ctl,
        )
        .unwrap(),
    )
}

#[test]
fn duplicate_launch_rejected_and_cancel_is_not_a_terminal_state_until_join() {
    let (source, published) = inputs();
    let mut jobs = Jobs::default();
    let old = jobs.review().unwrap();
    let ticket = jobs.review().unwrap();
    assert!(jobs.approve(&old, policy()).is_err());
    jobs.approve(&ticket, policy()).unwrap();
    let run = jobs.begin(&ticket).unwrap();
    assert!(jobs.begin(&ticket).is_err());
    assert!(jobs.review().is_err());
    assert!(jobs.cancel("other").is_err());
    jobs.cancel(&run.id).unwrap();
    assert!(matches!(
        jobs.status(&run.id),
        Ok(Status::Running {
            cancelling: true,
            ..
        })
    ));
    let result = run.execute(&source, &published);
    assert_eq!(result.err(), Some(Code::Cancelled));
    assert!(!jobs.finish(&run.id, Err(Code::Cancelled), None));
    let Ok(Status::Stopped {
        code: Code::Cancelled,
        retry,
    }) = jobs.status(&run.id)
    else {
        panic!()
    };
    assert!(jobs.begin(&ticket).is_err());
    let second = jobs.begin(&retry).unwrap();
    assert_ne!(second.id, run.id);
    assert!(jobs.status(&run.id).is_err());
    assert!(!jobs.finish(&run.id, Err(Code::ReadFailed), None));
    assert!(jobs.busy());
    let result = second.execute(&source, &published);
    assert!(result.is_ok());
    assert!(!jobs.finish(&second.id, result, None));
    assert!(matches!(
        jobs.status(&second.id),
        Ok(Status::Ready {
            execution: Execution::Complete
        })
    ));
    assert!(jobs.begin(&retry).is_err());
    assert!(jobs.report(&run.id).is_err());
    let check = jobs.report(&second.id).unwrap();
    let page = crate::results::render(&check, [0; 3], None);
    let json = serde_json::to_value(page).unwrap();
    assert_eq!(json["statistics"], "equal");
    assert_eq!(json["differences"]["total"], 0);
    assert!(json["totals"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s.as_str().unwrap().contains("150.30 元")));
    assert!(!json.to_string().contains("S001"));
    jobs.review().unwrap();
    assert!(jobs.report(&second.id).is_err());
}

#[test]
fn cancellation_wins_after_computation_and_shutdown_waits_for_worker() {
    let (source, published) = inputs();
    let mut jobs = Jobs::default();
    let key = jobs.review().unwrap();
    jobs.approve(&key, policy()).unwrap();
    let run = jobs.begin(&key).unwrap();
    let result = run.execute(&source, &published);
    assert!(result.is_ok());
    assert!(jobs.close());
    assert!(jobs.busy());
    assert!(jobs.finish(&run.id, result, None));
    assert!(matches!(
        jobs.status(&run.id),
        Ok(Status::Stopped {
            code: Code::Cancelled,
            ..
        })
    ));
    assert!(!jobs.close());
}
