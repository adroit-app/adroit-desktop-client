use super::*;

#[test]
fn an_ask_done_has_no_failure_and_any_other_answer_says_why() {
    assert_eq!(failure(Answer::Done), None);
    assert_eq!(
        failure(Answer::Failed {
            text: "no room".into()
        }),
        Some("no room".to_string())
    );
    let odd = Answer::LoginStanding {
        standing: adroit_model::profile::LoginStanding::LoggedIn,
    };
    assert_eq!(
        failure(odd.clone()),
        Some(format!("the work host answered {odd:?}"))
    );
    assert_eq!(
        refusal(odd.clone()),
        format!("the work host answered {odd:?}")
    );
}
