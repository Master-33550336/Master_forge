//! The fixture stands in for a single authorized connector call. No paths,
//! project credentials or source bytes cross the handler interface.
use super::{Access, SourceError, register_source};
use mf_types::records::{DataSource, Set};

fn source() -> DataSource {
    DataSource {
        revision: [1; 32],
        content: [2; 32],
        licence: Some([3; 32]),
        purposes: Set(vec!["fixture".into()]),
        locality: [4; 32],
    }
}

#[test]
fn registration_is_not_approval_for_use() {
    let mut current = source();
    let mut registered = register_source(current.clone(), &current).unwrap();
    let permission = Access {
        purpose: "fixture",
        locality: [4; 32],
    };
    assert_eq!(registered.check(&current, &permission), Ok(()));
    current.licence = None;
    assert_eq!(
        registered.check(&current, &permission),
        Err(SourceError::Changed)
    );
    registered = register_source(current.clone(), &current).unwrap();
    assert_eq!(registered.descriptor(), &current);
    assert_eq!(
        registered.check(&current, &permission),
        Err(SourceError::Licence)
    );
    current = source();
    current.purposes.0.clear();
    let without_purpose = register_source(current.clone(), &current).unwrap();
    assert_eq!(
        without_purpose.check(&current, &permission),
        Err(SourceError::Purpose)
    );
}

#[test]
fn purpose_and_placement_are_exact_and_current() {
    let current = source();
    let registered = register_source(current.clone(), &current).unwrap();
    for purpose in ["other", "Fixture", "fixture ", ""] {
        assert_eq!(
            registered.check(
                &current,
                &Access {
                    purpose,
                    locality: [4; 32]
                }
            ),
            Err(SourceError::Purpose)
        );
    }
    assert_eq!(
        registered.check(
            &current,
            &Access {
                purpose: "fixture",
                locality: [5; 32]
            }
        ),
        Err(SourceError::Locality)
    );
}

#[test]
fn every_frozen_field_is_bound_again_at_use() {
    let original = source();
    let registered = register_source(original.clone(), &original).unwrap();
    let permission = Access {
        purpose: "fixture",
        locality: [4; 32],
    };
    for changed in [
        DataSource {
            revision: [11; 32],
            ..source()
        },
        DataSource {
            content: [12; 32],
            ..source()
        },
        DataSource {
            licence: Some([13; 32]),
            ..source()
        },
        DataSource {
            purposes: Set(vec!["fixture".into(), "training".into()]),
            ..source()
        },
        DataSource {
            locality: [14; 32],
            ..source()
        },
    ] {
        assert!(matches!(
            register_source(original.clone(), &changed),
            Err(SourceError::Changed)
        ));
        assert_eq!(
            registered.check(&changed, &permission),
            Err(SourceError::Changed)
        );
        let next = register_source(changed.clone(), &changed).unwrap();
        assert_ne!(next.descriptor(), registered.descriptor());
        assert_eq!(registered.descriptor(), &original);
    }
}
