use super::*;

/// The check to run after adding a theme or a role: every bundled theme
/// parses, gives every role a color, and names nothing that is not a role.
#[test]
fn every_bundled_theme_gives_every_role_a_color() {
    let mut ids = Vec::new();
    let mut base = None;
    for &(id, json) in BUNDLED {
        let (theme, problems) = Theme::parse(id, json, base.as_ref())
            .unwrap_or_else(|error| panic!("themes/{id}.json does not parse: {error}"));
        assert!(
            problems.is_empty(),
            "themes/{id}.json:\n  {}",
            problems.join("\n  ")
        );
        assert!(
            !theme.name.trim().is_empty(),
            "themes/{id}.json has no name"
        );
        assert!(!ids.contains(&id), "theme id `{id}` is bundled twice");
        ids.push(id);
        base.get_or_insert(theme.tokens);
    }
}

/// Settings lists the themes without making them: what it shows is what
/// each is called once it is drawn with, at the place it is switched to by.
#[test]
fn the_list_names_each_theme_as_the_theme_does() {
    let listed: Vec<_> = names().collect();
    assert_eq!(listed.len(), BUNDLED.len());
    for (index, (id, name)) in listed.into_iter().enumerate() {
        let theme = bundled(index);
        assert_eq!((theme.id, &theme.name), (id, &name));
        assert_eq!(index_of(id), Some(index));
    }
}

/// Whichever theme is made first, the ones after the default fall back on
/// it: making one alone gives what making them all in order gave.
#[test]
fn a_theme_is_the_same_whatever_was_made_before_it() {
    let (default, _) = Theme::parse(BUNDLED[0].0, BUNDLED[0].1, None).unwrap();
    for index in (0..BUNDLED.len()).rev() {
        let (id, json) = BUNDLED[index];
        let base = (index > 0).then_some(&default.tokens);
        let (alone, _) = Theme::parse(id, json, base).unwrap();
        let theme = bundled(index);
        for role in ROLES {
            assert_eq!(
                theme.tokens.color(role.name()),
                alone.tokens.color(role.name()),
                "{id}: {}",
                role.name()
            );
        }
    }
}

#[test]
fn a_file_that_is_no_theme_draws_as_the_default() {
    let (default, _) = Theme::parse(BUNDLED[0].0, BUNDLED[0].1, None).unwrap();
    let torn = Theme::load("torn", "{ \"name\": \"To", Some(&default.tokens));
    assert_eq!((torn.id, torn.name.as_str()), ("torn", "torn"));
    let odd = r#"{ "name": "Odd", "appearance": "dim", "colors": {} }"#;
    let odd = Theme::load("odd", odd, Some(&default.tokens));
    assert_eq!(odd.name, "Odd");
    for theme in [torn, odd] {
        for role in ROLES {
            assert_eq!(
                theme.tokens.color(role.name()),
                default.tokens.color(role.name())
            );
        }
    }
}

#[test]
fn a_theme_falls_back_on_the_default_for_roles_it_gets_wrong() {
    let (default, _) = Theme::parse(BUNDLED[0].0, BUNDLED[0].1, None).unwrap();
    let json = r##"{ "name": "Odd", "appearance": "light", "colors": {
        "text": "nope", "accent": "#ff0000", "glow": "#00ff00"
    } }"##;
    let (theme, problems) = Theme::parse("odd", json, Some(&default.tokens)).unwrap();
    assert!(problems.contains(&"`glow` is not a color role".to_owned()));
    assert!(problems.contains(&"`text`: \"nope\" is not a color".to_owned()));
    assert!(problems.contains(&"`surface` is missing".to_owned()));
    let color = |tokens: &Tokens, role: Role| tokens.color(role.name()).unwrap();
    assert_eq!(color(&theme.tokens, TEXT), color(&default.tokens, TEXT));
    assert_eq!(
        color(&theme.tokens, SURFACE),
        color(&default.tokens, SURFACE)
    );
    assert_ne!(color(&theme.tokens, ACCENT), color(&default.tokens, ACCENT));
    // NSH's own names follow the roles.
    assert_eq!(
        theme.tokens.color("primary"),
        Some(color(&theme.tokens, ACCENT))
    );
}
