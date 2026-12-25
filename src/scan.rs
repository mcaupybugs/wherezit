use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result;

use crate::capture;
use crate::icons::Icons;
use crate::snapshot::Snapshot;
use crate::{Source, Target, ax, merge, models, ocr};

const DETECTOR: &str = "icon_detect_v3.mlpackage";

/// The detector inside the app, or in the models folder when run from the source code.
fn detector_path() -> PathBuf {
    let program = std::env::current_exe().unwrap_or_default();
    let inside = program.parent().unwrap_or(&program).join("../Resources").join(DETECTOR);
    if inside.exists() { inside } else { models::folder().join(DETECTOR) }
}

/// The icon detector, or `None` with a note if it isn't installed.
pub fn detector() -> Option<Icons> {
    let start = Instant::now();
    match Icons::load(&detector_path(), &models::folder()) {
        Ok(icons) => {
            println!("detector loaded  {:>5} ms", start.elapsed().as_millis());
            Some(icons)
        }
        Err(error) => {
            println!("note: running without the icon detector ({error})");
            None
        }
    }
}

/// Lists everything clickable in the named app, or whichever app is in front.
pub fn scan(app: Option<&str>, detector: Option<&Icons>) -> Result<Snapshot> {
    let start = Instant::now();
    let shot = capture::capture(app)?;
    println!("capture          {:>5} ms", start.elapsed().as_millis());

    let start = Instant::now();
    let (controls, menus, outside, lines, icons, icons_time) = std::thread::scope(|scope| {
        let controls = scope.spawn(|| (ax::find(shot.pid, &shot.region), start.elapsed()));
        let menus = scope.spawn(|| ax::menus(shot.pid));
        let outside = scope.spawn(ax::outside);
        let lines = scope.spawn(|| (ocr::find(&shot), start.elapsed()));
        let icons = detector.map_or(Ok(Vec::new()), |d| d.find(&shot));
        let icons_time = start.elapsed();
        (controls.join().unwrap(), menus.join().unwrap(), outside.join().unwrap(), lines.join().unwrap(), icons, icons_time)
    });
    let (controls, controls_time) = controls;
    let (lines, lines_time) = lines;
    let (lines, icons) = (lines?, icons?);
    println!("accessibility    {:>5} ms  {} found", controls_time.as_millis(), controls.len());
    println!("text             {:>5} ms  {} lines", lines_time.as_millis(), lines.len());
    println!("icons            {:>5} ms  {} found", icons_time.as_millis(), icons.len());
    if !ax::allowed() {
        println!("note: Accessibility is not allowed for this app, so that finder was skipped");
    }

    let mut targets = merge::merge(controls, lines, icons);
    let mut menus = menus;
    if !shot.menus.is_empty() {
        // An open menu is on the list already, and clicks elsewhere only close it.
        menus.clear();
        targets.retain(|t| {
            t.role == "menubaritem" || shot.menus.iter().any(|menu| menu.contains(t.rect.center()))
        });
    } else {
        for mut target in outside {
            target.id = targets.len() + 1;
            targets.push(target);
        }
    }
    let count = |source| targets.iter().filter(|t| t.source == source).count();
    println!(
        "{}: {} targets ({} accessibility, {} text, {} icon), {} without a name",
        shot.app,
        targets.len(),
        count(Source::Accessibility),
        count(Source::Text),
        count(Source::Icon),
        targets.iter().filter(|t| t.name.is_empty()).count(),
    );
    Snapshot::new(&shot, targets, menus)
}

/// Finds a target by its number or name. The closest name wins, and controls beat plain text.
pub fn pick<'a>(targets: &'a [Target], wanted: &str) -> Option<&'a Target> {
    if let Ok(id) = wanted.parse::<usize>() {
        return targets.iter().find(|t| t.id == id);
    }
    let wanted = wanted.to_lowercase();
    targets
        .iter()
        .filter(|t| t.name.to_lowercase().contains(&wanted))
        .min_by_key(|t| (t.name.chars().count(), t.source == Source::Text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rect;

    #[test]
    fn picks_by_number_or_closest_name() {
        let mut targets: Vec<Target> = [("Export Settings", Source::Icon), ("Export", Source::Text), ("Export", Source::Icon)]
            .map(|(name, source)| Target::new(Rect::default(), name, "button", source))
            .into();
        for (i, target) in targets.iter_mut().enumerate() {
            target.id = i + 1;
        }
        let id = |wanted| pick(&targets, wanted).map(|t| t.id);
        assert_eq!(id("1"), Some(1));
        assert_eq!(id("export"), Some(3));
        assert_eq!(id("settings"), Some(1));
        assert_eq!(id("import"), None);
    }
}
