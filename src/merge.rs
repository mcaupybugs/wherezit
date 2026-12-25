use crate::ocr::Word;
use crate::{Rect, Source, Target};

/// A box around more lines than this is a panel, not something to click.
const MOST_LINES: usize = 3;
const BIGGEST_ICON: f64 = 60_000.0;

/// Joins what the three finders saw into one list, with each thing listed once.
pub fn merge(controls: Vec<Target>, lines: Vec<Vec<Word>>, icons: Vec<Target>) -> Vec<Target> {
    let mut all: Vec<Target> = Vec::new();
    for control in controls {
        if all.iter().all(|t| t.rect.iou(&control.rect) < 0.9) {
            all.push(control);
        }
    }
    for icon in tidy(icons, &lines) {
        let taken = all.iter().any(|t| same(&t.rect, &icon.rect));
        if !taken {
            all.push(icon);
        }
    }

    // Each word belongs to the smallest box around it. What's left is plain text.
    let mut names = vec![Vec::new(); all.len()];
    let mut texts = Vec::new();
    for line in &lines {
        let mut loose: Vec<&Word> = Vec::new();
        for word in line {
            let owner = (0..all.len())
                .filter(|&i| all[i].role != "textarea" && holds(&all[i].rect, &word.rect))
                .min_by(|&a, &b| all[a].rect.area().total_cmp(&all[b].rect.area()));
            match owner {
                Some(owner) => {
                    names[owner].push(word.text.as_str());
                    texts.extend(labels(&std::mem::take(&mut loose)));
                }
                None => loose.push(word),
            }
        }
        texts.extend(labels(&loose));
    }
    for (target, words) in all.iter_mut().zip(names) {
        if target.name.is_empty() && !words.is_empty() {
            target.name = words.join(" ");
            if target.source == Source::Icon {
                target.role = "button".into();
            }
        }
    }
    all.extend(texts);
    name_toggles(&mut all);

    // A nameless box cutting across the edge of a named one is a detector slip.
    let named: Vec<Rect> = all.iter().filter(|t| !t.name.is_empty()).map(|t| t.rect).collect();
    all.retain(|t| {
        let cuts = |n: &Rect| {
            let shared = n.overlap(&t.rect) / t.rect.area();
            n.area() > t.rect.area() && shared > 0.05 && shared < 0.7
        };
        !t.name.is_empty() || t.source != Source::Icon || !named.iter().any(cuts)
    });

    all.sort_by(|a, b| {
        let row = |t: &Target| (t.rect.center().1 / 12.0) as i64;
        row(a).cmp(&row(b)).then(a.rect.x.total_cmp(&b.rect.x))
    });
    for (i, target) in all.iter_mut().enumerate() {
        target.id = i + 1;
    }
    all
}

/// Names a bare switch after the closest label to its left on the same row.
fn name_toggles(all: &mut [Target]) {
    for i in 0..all.len() {
        if !all[i].name.is_empty() || !matches!(all[i].role.as_str(), "checkbox" | "switch") {
            continue;
        }
        let toggle = all[i].rect;
        let label = all
            .iter()
            .filter(|t| !t.name.is_empty() && t.rect.x < toggle.x && t.rect.h < 4.0 * toggle.h)
            .filter(|t| (t.rect.center().1 - toggle.center().1).abs() < toggle.h * 0.6)
            .max_by(|a, b| (a.rect.x + a.rect.w).total_cmp(&(b.rect.x + b.rect.w)));
        if let Some(label) = label {
            all[i].name = label.name.clone();
        }
    }
}

/// Drops panels and the inner copy of boxes detected twice.
fn tidy(mut icons: Vec<Target>, lines: &[Vec<Word>]) -> Vec<Target> {
    icons.retain(|icon| {
        let inside = lines.iter().filter(|l| l.iter().any(|w| holds(&icon.rect, &w.rect))).count();
        inside <= MOST_LINES && (inside > 0 || icon.rect.area() < BIGGEST_ICON)
    });
    icons.sort_by(|a, b| b.rect.area().total_cmp(&a.rect.area()));
    let mut kept: Vec<Target> = Vec::new();
    for icon in icons {
        if !kept.iter().any(|k| same(&k.rect, &icon.rect)) {
            kept.push(icon);
        }
    }
    kept
}

/// Whether two boxes mark one thing: nearly equal, or one snugly inside the other.
fn same(a: &Rect, b: &Rect) -> bool {
    let (big, small) = if a.area() > b.area() { (a, b) } else { (b, a) };
    a.iou(b) > 0.5 || (holds(big, small) && big.area() < 4.0 * small.area())
}

/// Whether most of `inner` lies within `outer`.
fn holds(outer: &Rect, inner: &Rect) -> bool {
    outer.overlap(inner) > 0.7 * inner.area()
}

/// Joins neighbouring words. A gap wider than the text is tall means a new label.
fn labels(words: &[&Word]) -> Vec<Target> {
    let mut all: Vec<Target> = Vec::new();
    for word in words {
        match all.last_mut() {
            Some(t) if word.rect.x - (t.rect.x + t.rect.w) < t.rect.h.min(word.rect.h) => {
                t.name.push(' ');
                t.name.push_str(&word.text);
                t.rect = t.rect.union(&word.rect);
            }
            _ => all.push(Target::new(word.rect, word.text.as_str(), "text", Source::Text)),
        }
    }
    all.retain(|t| t.name.chars().any(char::is_alphanumeric));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(rect: [f64; 4], name: &str, source: Source) -> Target {
        let [x, y, w, h] = rect;
        Target::new(Rect::new(x, y, w, h), name, "button", source)
    }

    fn word(x: f64, text: &str) -> Word {
        Word { text: text.into(), rect: Rect::new(x, 5.0, 30.0, 12.0) }
    }

    fn names(all: &[Target]) -> Vec<&str> {
        all.iter().map(|t| t.name.as_str()).collect()
    }

    #[test]
    fn one_button_seen_three_ways_is_listed_once() {
        let all = merge(
            vec![target([0., 0., 80., 24.], "Export", Source::Accessibility)],
            vec![vec![word(20., "Export")]],
            vec![target([1., 1., 78., 22.], "", Source::Icon)],
        );
        assert_eq!(names(&all), ["Export"]);
        assert_eq!(all[0].source, Source::Accessibility);
    }

    #[test]
    fn an_unnamed_control_takes_its_label_from_the_text() {
        let control = target([0., 0., 80., 24.], "", Source::Accessibility);
        let all = merge(vec![control], vec![vec![word(20., "Export")]], vec![]);
        assert_eq!(names(&all), ["Export"]);
    }

    #[test]
    fn a_line_across_two_buttons_is_shared_between_them() {
        let icons = vec![
            target([0., 0., 40., 24.], "", Source::Icon),
            target([50., 0., 40., 24.], "", Source::Icon),
        ];
        let all = merge(vec![], vec![vec![word(5., "Edit"), word(55., "Color")]], icons);
        assert_eq!(names(&all), ["Edit", "Color"]);
    }

    #[test]
    fn a_link_inside_a_sentence_stands_alone() {
        let icons = vec![target([68., 3., 34., 16.], "", Source::Icon)];
        let line = vec![word(0., "to"), word(34., "learn"), word(70., "more")];
        assert_eq!(names(&merge(vec![], vec![line], icons)), ["to learn", "more"]);
    }

    #[test]
    fn a_wide_gap_starts_a_new_label() {
        let line = vec![word(0., "Save"), word(34., "As"), word(100., "Export")];
        assert_eq!(names(&merge(vec![], vec![line], vec![])), ["Save As", "Export"]);
    }

    #[test]
    fn a_bare_switch_is_named_after_its_row() {
        let mut switch = target([300., 3., 36., 16.], "", Source::Accessibility);
        switch.role = "checkbox".into();
        let mut below = word(0., "Zoom");
        below.rect.y = 45.0;
        let all = merge(vec![switch], vec![vec![word(0., "Loom")], vec![below]], vec![]);
        assert_eq!(names(&all), ["Loom", "Loom", "Zoom"]);
    }

    #[test]
    fn nested_boxes_and_edge_slivers_are_dropped() {
        let icons = vec![
            target([200., 0., 30., 30.], "", Source::Icon),
            target([205., 5., 20., 20.], "", Source::Icon),
            target([20., 0., 100., 24.], "", Source::Icon),
            target([0., 0., 30., 24.], "", Source::Icon),
        ];
        let all = merge(vec![], vec![vec![word(40., "Row")]], icons);
        assert_eq!(names(&all), ["Row", ""]);
    }
}
