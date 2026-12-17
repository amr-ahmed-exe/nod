use super::*;
use std::sync::OnceLock;

const OFF: &str = "builtin_skills_off";
const TURNED_OFF: &str =
    "This built-in skill is turned off. The owner can turn it on in Settings, Skills.";
const SOURCES: [&str; 8] = [
    include_str!("builtin/morning-brief.md"),
    include_str!("builtin/inbox-triage.md"),
    include_str!("builtin/meeting-prep.md"),
    include_str!("builtin/compare-and-decide.md"),
    include_str!("builtin/price-watch.md"),
    include_str!("builtin/document-from-request.md"),
    include_str!("builtin/chase-follow-up.md"),
    include_str!("builtin/weekly-review.md"),
];

pub(crate) struct Builtin {
    pub name: String,
    pub description: String,
    pub body: String,
}

fn parse(source: &str) -> Option<Builtin> {
    let mut lines = source.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let (mut name, mut description) = (None, None);
    for line in lines.by_ref() {
        if line.trim() == "---" {
            break;
        }
        match line.split_once(':') {
            Some(("name", value)) => name = Some(value.trim().to_string()),
            Some(("description", value)) => description = Some(value.trim().to_string()),
            _ => {}
        }
    }
    let body = lines.collect::<Vec<_>>().join("\n").trim().to_string();
    Some(Builtin {
        name: name.filter(|name| valid_name(name))?,
        description: description.filter(|text| !text.is_empty())?,
        body: Some(body).filter(|text| !text.is_empty())?,
    })
}

pub(crate) fn all() -> &'static [Builtin] {
    static SKILLS: OnceLock<Vec<Builtin>> = OnceLock::new();
    SKILLS.get_or_init(|| SOURCES.iter().filter_map(|source| parse(source)).collect())
}

pub(crate) fn find(name: &str) -> Option<&'static Builtin> {
    all().iter().find(|skill| skill.name == name)
}

fn enabled(store: &Store, name: &str) -> bool {
    store.get(OFF, name).is_none()
}

pub(crate) fn is_on(store: &Store, name: &str) -> bool {
    find(name).is_some() && enabled(store, name)
}

pub(crate) fn list(store: &Store, shadowed: &[String]) -> Vec<Value> {
    all()
        .iter()
        .filter(|skill| !shadowed.contains(&skill.name))
        .map(|skill| {
            json!({
                "name": skill.name,
                "description": skill.description,
                "body": skill.body,
                "enabled": enabled(store, &skill.name)
            })
        })
        .collect()
}

pub(crate) fn index(store: &Store, shadowed: &[String]) -> Vec<Value> {
    all()
        .iter()
        .filter(|skill| enabled(store, &skill.name) && !shadowed.contains(&skill.name))
        .map(|skill| {
            json!({
                "name": skill.name,
                "description": format!("{} (built-in skill)", skill.description)
            })
        })
        .collect()
}

pub(crate) fn read(store: &Store, name: &str) -> Option<Result<Value, String>> {
    let skill = find(name)?;
    Some(if enabled(store, name) {
        Ok(json!({
            "name": skill.name,
            "description": skill.description,
            "body": skill.body,
            "builtIn": true
        }))
    } else {
        Err(TURNED_OFF.to_string())
    })
}

pub(super) fn switch(ctx: &Ctx, name: &str) -> Reply {
    let Some(skill) = find(name) else {
        return Reply::error(404, SKILL_MISSING);
    };
    let Some(on) = ctx
        .body
        .as_object()
        .filter(|body| body.len() == 1)
        .and_then(|body| body.get("enabled"))
        .and_then(Value::as_bool)
    else {
        return Reply::error(400, "Check the supplied values.");
    };
    let saved = if on {
        ctx.store.delete(OFF, &skill.name);
        Ok(())
    } else {
        ctx.store
            .put(OFF, &skill.name, &json!({ "name": skill.name }))
    };
    match saved {
        Ok(()) => changed(ctx, None, None),
        Err(error) => Reply::error(500, error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_built_in_skill_is_short_safe_and_works_without_any_one_app() {
        assert_eq!(all().len(), SOURCES.len());
        let mut names = HashSet::new();
        for (skill, source) in all().iter().zip(SOURCES) {
            assert!(names.insert(skill.name.clone()), "{}", skill.name);
            assert!(source.lines().count() < 60, "{}", skill.name);
            assert!(skill.description.chars().count() <= SKILL_DESCRIPTION_CHARS);
            assert!(skill.body.chars().count() <= SKILL_CHARS);
            assert!(source.is_ascii(), "{}", skill.name);
            for text in [&skill.description, &skill.body] {
                assert!(!unsafe_text(text), "{}", skill.name);
                assert!(skills::hidden_order(text).is_none(), "{}", skill.name);
                assert_eq!(&skills::visible_text(text), text);
                assert!(!text.contains("://"));
            }
            assert!(skill.body.contains("approval"), "{}", skill.name);
            assert!(skill.body.contains("Checks"), "{}", skill.name);
            assert!(skill.body.contains("Output"), "{}", skill.name);
            for app in ["Gmail", "Outlook", "Slack", "Notion"] {
                assert!(!skill.body.contains(app), "{} names {app}", skill.name);
            }
        }
        let searching = all()
            .iter()
            .filter(|skill| skill.body.contains("SEARCH_TOOLS"))
            .count();
        assert!(searching >= 6);
    }

    #[test]
    fn a_turned_off_skill_leaves_the_index_and_cannot_be_read_and_never_a_learned_one() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(index(&store, &[]).len(), all().len());
        assert!(
            index(&store, &[])
                .iter()
                .all(|row| text(row, "description").ends_with("(built-in skill)"))
        );
        store
            .put(OFF, "weekly-review", &json!({ "name": "weekly-review" }))
            .unwrap();
        assert_eq!(index(&store, &[]).len(), all().len() - 1);
        assert!(read(&store, "weekly-review").unwrap().is_err());
        assert_eq!(
            read(&store, "morning-brief").unwrap().unwrap()["builtIn"],
            json!(true)
        );
        assert!(read(&store, "pay-bills").is_none());
        assert!(
            skills::index(&store)
                .iter()
                .any(|row| text(row, "name") == "morning-brief")
        );
        assert!(
            !skills::index(&store)
                .iter()
                .any(|row| text(row, "name") == "weekly-review")
        );
        assert!(
            !list(&store, &[])[all().len() - 1]["enabled"]
                .as_bool()
                .unwrap()
        );
    }

    #[test]
    fn built_in_names_cannot_be_taken_by_a_learned_or_written_skill() {
        let store = Store::open_in_memory().unwrap();
        let refused = skills::learn_with(
            &store,
            &json!({ "action": "save", "name": "morning-brief", "description": "Mine", "body": "1. Do it." }),
            "turn-1",
            &|| false,
            &|_, _, _, _| Ok(Some(("Mine".to_string(), "1. Do it.".to_string()))),
        );
        assert_eq!(refused.unwrap_err().reason, "name_taken");
    }
}
