//! Codes sur le fil des classes et des priorités (D-023).

use mx_core::{DataClass, Priority, UnknownCode};

#[test]
fn classes_have_the_codes_of_d023() {
    for (class, code) in [
        (DataClass::Obs, 0),
        (DataClass::State, 1),
        (DataClass::Order, 2),
    ] {
        assert_eq!(class.code(), code);
        assert_eq!(DataClass::try_from(code), Ok(class));
    }
}

#[test]
fn refuses_every_unknown_class_code() {
    for code in 3..=u8::MAX {
        assert_eq!(DataClass::try_from(code), Err(UnknownCode(code)));
    }
}

#[test]
fn priorities_have_the_codes_of_d023() {
    for (priority, code) in [
        (Priority::Routine, 0),
        (Priority::Immediate, 1),
        (Priority::Flash, 2),
    ] {
        assert_eq!(priority.code(), code);
        assert_eq!(Priority::try_from(code), Ok(priority));
    }
}

#[test]
fn refuses_every_unknown_priority_code() {
    for code in 3..=u8::MAX {
        assert_eq!(Priority::try_from(code), Err(UnknownCode(code)));
    }
}
