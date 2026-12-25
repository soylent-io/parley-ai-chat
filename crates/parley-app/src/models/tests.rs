use parley_core::clock::FakeClock;
use parley_core::endpoint::PresetId;
use parley_providers::preset::info;

use super::*;

const HOUR: UnixMillis = 60 * 60 * 1000;

fn endpoint(id: &str) -> Endpoint {
    Endpoint {
        id: id.into(),
        name: id.to_uppercase(),
        ..info(PresetId::Ollama).endpoint()
    }
}

fn models_of(ids: &[&str]) -> Vec<ModelInfo> {
    let model = |id: &&str| ModelInfo {
        id: (*id).into(),
        display_name: (*id).into(),
        ..ModelInfo::default()
    };
    ids.iter().map(model).collect()
}

fn models() -> (Models, Arc<FakeClock>) {
    let clock = Arc::new(FakeClock::new(100 * HOUR));
    (Models::new(clock.clone(), || TimeZone::UTC), clock)
}

/// The number of the only effect, a fetch.
fn fetch(effects: &[Effect]) -> u64 {
    match effects {
        [Effect::Fetch(number, _)] => *number,
        _ => panic!("{effects:?}"),
    }
}

#[test]
fn status_line() {
    let (mut models, _) = models();
    let settings = Settings::default();
    let a = endpoint("a");
    let status = |models: &Models, model| models.status(&a, model);
    assert_eq!(status(&models, Some("m")), "Models not loaded");
    let first = fetch(&models.refresh_if_old(&a));
    assert_eq!(status(&models, None), "Loading the models…");
    let failed = Message::Fetched(a.id.clone(), first, Err("offline".into()));
    models.update(failed, &settings);
    assert_eq!(status(&models, None), "Refresh failed: offline");
    models.set(a.id.clone(), models_of(&["m:latest"]));
    let updated = "Updated Jan 5, 04:00";
    assert_eq!(status(&models, Some("m")), updated);
    assert_eq!(status(&models, None), updated);
    let unlisted = format!("Not listed by A · {updated}");
    assert_eq!(status(&models, Some("x")), unlisted);
    // A server without a list lists nothing.
    models.set(a.id.clone(), vec![]);
    assert_eq!(status(&models, Some("x")), updated);
}

#[test]
fn refreshed_after_a_day() {
    let (mut models, clock) = models();
    let a = endpoint("a");
    models.set(a.id.clone(), models_of(&["m"]));
    clock.advance(24 * HOUR);
    assert_eq!(models.refresh_if_old(&a), []);
    clock.advance(1);
    fetch(&models.refresh_if_old(&a));
    assert_eq!(models.refresh_if_old(&a), [], "running");
}

#[test]
fn outdated_fetch_is_ignored() {
    let (mut models, _) = models();
    let settings = Settings::default();
    let a = endpoint("a");
    let old = fetch(&models.refresh_if_old(&a));
    let effects = models.connection_changed(&a);
    assert_eq!(effects[0], Effect::Delete(a.id.clone()));
    let new = fetch(&effects[1..]);
    let fetched = |number, id: &str| Message::Fetched(a.id.clone(), number, Ok(models_of(&[id])));
    assert_eq!(models.update(fetched(old, "old"), &settings), []);
    assert_eq!(models.list(&a.id), []);
    let effects = models.update(fetched(new, "new"), &settings);
    assert!(matches!(&effects[..], [Effect::Save(..)]));
    assert_eq!(models.list(&a.id), models_of(&["new"]));

    let late = fetch(&models.connection_changed(&a)[1..]);
    models.forget(&a.id);
    assert_eq!(models.update(fetched(late, "late"), &settings), []);
    assert_eq!(models.list(&a.id), []);
}

#[test]
fn cached_lists_do_not_replace_newer_ones() {
    let (mut models, _) = models();
    let cached = |id: &str| {
        let list = ModelList {
            fetched_at: 0,
            models: models_of(&["cached"]),
        };
        (EndpointId::from(id), list)
    };
    models.set("a".into(), models_of(&["new"]));
    // Fails: the cached list is still useful.
    models.refresh_if_old(&endpoint("b"));
    let loaded = Message::Loaded(vec![cached("a"), cached("b")]);
    models.update(loaded, &Settings::default());
    assert_eq!(models.list(&"a".into()), models_of(&["new"]));
    assert_eq!(models.list(&"b".into()), models_of(&["cached"]));
}

#[test]
fn changes_before_the_cached_lists_are_stored_later() {
    let (mut models, _) = models();
    let settings = Settings::default();
    let cached = |id: &str| {
        let list = ModelList {
            fetched_at: 0,
            models: models_of(&["cached"]),
        };
        (EndpointId::from(id), list)
    };
    let changed = endpoint("a");
    models.connection_changed(&changed);
    let failed = Message::Fetched("a".into(), models.fetches, Err("Offline".into()));
    models.update(failed, &settings);
    let saved = models.set("b".into(), models_of(&["new"]));
    let lists = vec![cached("a"), cached("b"), cached("c")];
    let effects = models.update(Message::Loaded(lists), &settings);
    assert_eq!(effects.len(), 2);
    assert!(effects.contains(&Effect::Delete("a".into())) && effects.contains(&saved));
    assert_eq!(models.list(&"a".into()), []);
    assert_eq!(models.list(&"b".into()), models_of(&["new"]));
    assert_eq!(models.list(&"c".into()), models_of(&["cached"]));
}

#[test]
fn typed_text_survives_a_new_list() {
    let (mut models, _) = models();
    let a = EndpointId::from("a");
    models.show(Place::Chat, Some(&a));
    let typed = Message::Typed(Place::Chat, "mine".into());
    models.update(typed, &Settings::default());
    let labels = |models: &Models| -> Vec<_> {
        let options = models.choices(Place::Chat).options().iter();
        options.map(ToString::to_string).collect()
    };
    assert_eq!(labels(&models), ["Use “mine”"]);
    models.set(a.clone(), models_of(&["m"]));
    models.show(Place::Chat, Some(&a));
    assert_eq!(labels(&models), ["m", "Use “mine”"]);
    // Of another endpoint.
    models.show(Place::Chat, Some(&"b".into()));
    assert_eq!(labels(&models), [""; 0]);
    models.show(Place::Chat, Some(&a));
    assert_eq!(labels(&models), ["m"]);
}
