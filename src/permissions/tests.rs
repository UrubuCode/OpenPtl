use super::*;

#[test]
fn the_ids_are_unique() {
    let mut seen = std::collections::BTreeSet::new();
    for scope in CATALOGUE {
        assert!(seen.insert(scope.id), "{} appears twice", scope.id);
    }
}

/// Every scope has to say something true to the person.
#[test]
fn every_scope_explains_itself() {
    for scope in CATALOGUE {
        assert!(!scope.label.is_empty(), "{} has no label", scope.id);
        assert!(
            scope.label.len() > 10,
            "{} has a label too short to explain anything",
            scope.id,
        );
    }
}

/// The password scope MUST carry its caution.
///
/// Without it the consent screen would imply a limit the code does not
/// enforce, which is worse than no screen: it buys agreement with a
/// promise we cannot keep.
#[test]
fn filling_passwords_admits_its_reach() {
    let fill = find(WEBSITES_FILL).expect("the scope exists");
    assert!(!fill.caution.is_empty(), "it carries no caution");
    assert!(fill.caution.contains("every login"), "{}", fill.caution);
}

#[test]
fn an_unknown_scope_is_dropped_and_the_rest_survives() {
    let asked = vec![
        WEBSITES_LIST.to_string(),
        "sites.everything".to_string(),
        WEBSITES_LIST.to_string(),
    ];
    assert_eq!(clean(&asked), vec![WEBSITES_LIST.to_string()]);
}

#[test]
fn a_grant_only_allows_what_it_holds() {
    let grant = Grant {
        scopes: vec![WEBSITES_LIST.into()],
    };
    assert!(grant.reaches(WEBSITES_LIST));
    assert!(!grant.reaches(WEBSITES_FILL));
}

/// Only a leaf may be an id.
///
/// If `connections.sftp` were grantable, every leaf added under it later
/// would arrive already allowed for whoever agreed to the parent.
#[test]
fn no_parent_of_another_scope_is_itself_a_scope() {
    for scope in CATALOGUE {
        let prefix = format!("{}.", scope.id);
        for other in CATALOGUE {
            assert!(
                !other.id.starts_with(&prefix),
                "{} is a parent of {}, so it must not be grantable",
                scope.id,
                other.id,
            );
        }
    }
}

#[test]
fn commands_cover_the_typed_file_routes() {
    let grant = Grant {
        scopes: vec![SSH_EXEC.into()],
    };
    for covered in [SFTP_LIST, SFTP_READ, SFTP_WRITE, SFTP_CHMOD] {
        assert!(grant.reaches(covered), "{covered} is not covered");
    }
}

/// Writing a file and reading one are two reaches, not one.
///
/// A deploy tool that uploads has no business reading the server's keys.
#[test]
fn writing_files_does_not_cover_reading_them() {
    let grant = Grant {
        scopes: vec![SFTP_WRITE.into()],
    };
    assert!(!grant.reaches(SFTP_READ));
    assert!(!grant.reaches(SSH_EXEC), "and never the other way round");
}

/// The window shows what was ticked, never what it implies.
#[test]
fn holding_is_not_the_same_question_as_reaching() {
    let grant = Grant {
        scopes: vec![SSH_EXEC.into()],
    };
    assert!(grant.reaches(SFTP_READ));
    assert!(!grant.holds(SFTP_READ), "the person never ticked this");
}

/// Both sides of every covering pair have to exist, or the rule is a typo
/// that silently never fires.
#[test]
fn the_covering_table_names_real_scopes() {
    for (by, over) in COVERS {
        assert!(find(by).is_some(), "{by} is not a scope");
        assert!(find(over).is_some(), "{over} is not a scope");
        assert_ne!(by, over, "a scope covering itself says nothing");
    }
}

/// A scope narrowed per connection has to belong to a group that is about
/// a connection; anything else cannot be expressed in the release list.
#[test]
fn only_connection_work_narrows_per_connection() {
    for scope in CATALOGUE {
        if scope.per == Per::Connection {
            assert!(
                matches!(scope.group, Group::Ssh | Group::Sftp),
                "{} narrows per connection but is not about one",
                scope.id,
            );
        }
    }
}

/// Every scope has a heading, so the consent screen never has to invent one.
#[test]
fn every_group_has_a_heading() {
    for scope in CATALOGUE {
        assert!(
            !scope.group.heading().is_empty(),
            "{} sits under a nameless heading",
            scope.id,
        );
    }
}
