//! `#[derive(hermet::FormInput)]` as a site writes it: every type a field can be, and the rules, read from a body.
use hermet::{FormData, FormInput, Reason, Reject};

#[derive(hermet::FormInput, Debug, PartialEq)]
#[form(id = "booking")]
pub struct Booking {
    /// The name of who books
    #[field(required, max = 100)]
    name: String,
    #[field(required, email)]
    email: String,
    #[field(max = 2000)]
    pub message: Option<String>,
    #[field(min = 1, max = 10)]
    seats: u8,
    #[field(min = -5)]
    floor: Option<i32>,
    #[field(one_of("mail", "phone"), name = "reply-by")]
    reply_by: String,
    #[field(required)]
    terms: bool,
    subscribe: bool,
    #[field(max = 2, one_of("rust", "css", "html"))]
    topics: Vec<String>,
    #[field(hidden)]
    event: u64,
    #[field(raw, secret, required, min = 8)]
    #[field(name = "pass")]
    password: String,
}

/// No rule and no form name: the plainest input
#[derive(hermet::FormInput)]
struct Search {
    q: String,
}

fn form(body: &str) -> FormData {
    FormData::parse(body).unwrap()
}

#[test]
fn a_body_that_meets_every_rule_becomes_the_type() {
    let body = "name=+Ada+&email=ada%40example.com&message=&seats=2&floor=-1&reply-by=mail&terms=on&topics=rust&topics=css&event=7&pass=+12345678";
    let booking = form(body).read::<Booking>().unwrap().unwrap();
    assert_eq!(
        booking,
        Booking {
            name: "Ada".into(),
            email: "ada@example.com".into(),
            message: None,
            seats: 2,
            floor: Some(-1),
            reply_by: "mail".into(),
            terms: true,
            subscribe: false,
            topics: vec!["rust".into(), "css".into()],
            event: 7,
            password: " 12345678".into(),
        }
    );
    assert_eq!(form("q=+tea+").read::<Search>().unwrap().unwrap().q, "tea");
}

#[test]
fn each_field_that_fails_has_its_reason() {
    let body = "name=&email=ada&seats=11&floor=-6&reply-by=post&topics=rust&topics=css&topics=html&event=7&pass=short";
    let state = form(body).read::<Booking>().unwrap().unwrap_err();
    let reasons = [
        ("name", Reason::Missing),
        ("email", Reason::NotAnAddress),
        ("seats", Reason::TooLarge { max: 10 }),
        ("floor", Reason::TooSmall { min: -5 }),
        ("reply-by", Reason::NotAChoice),
        ("terms", Reason::Unchecked),
        ("topics", Reason::TooMany { max: 2 }),
        ("pass", Reason::TooShort { min: 8 }),
    ];
    for (field, reason) in reasons {
        assert_eq!(state.reason(field), Some(&reason), "{field}");
    }
    assert_eq!(state.reason("message"), None);
    // The IDs carry the form's name, and the values are the ones sent
    assert_eq!(state.error_id("reply-by"), "booking-reply-by-error");
    assert_eq!(state.value("email"), "ada");
    // The password is secret: it has its reason, and its value is not in the state
    assert_eq!(
        (state.value("pass"), state.values("pass").len()),
        (String::new(), 0)
    );
    assert_eq!(state.values("topics"), vec!["rust", "css", "html"]);
    // The blank form of the same type
    let blank = Booking::blank();
    assert!(!blank.is_refused());
    assert_eq!(blank.error_id("name"), "booking-name-error");
    assert_eq!(Search::blank().error_id("q"), "q-error");
    // A place of the page gives its own name, on the blank state and on the one shown again
    assert_eq!(
        Booking::blank().with_id("side").field_id("name"),
        "side-name"
    );
    assert_eq!(
        state.with_id("side").described_by_hint("name"),
        "side-name-hint side-name-error"
    );
}

#[test]
fn a_hidden_field_that_is_missing_is_a_bad_request() {
    let body = "name=Ada&email=ada%40example.com&seats=2&terms=on&pass=12345678";
    assert!(matches!(
        form(body).read::<Booking>(),
        Err(Reject::BadRequest)
    ));
    assert!(matches!(
        form(&format!("{body}&event=x")).read::<Booking>(),
        Err(Reject::BadRequest)
    ));
    assert!(form(&format!("{body}&event=1"))
        .read::<Booking>()
        .unwrap()
        .is_ok());
}
