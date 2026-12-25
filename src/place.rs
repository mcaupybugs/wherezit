use crate::Rect;

pub type Point = (f64, f64);

const LENGTH: f64 = 110.0;
/// Space between the arrow's tip and the target's outline.
const GAP: f64 = 12.0;
const MARGIN: f64 = 10.0;

/// Where to draw the arrow and its caption.
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    pub tail: Point,
    pub bend: Point,
    pub tip: Point,
    pub caption: Rect,
}

/// Finds a side of the target with room for the arrow and caption, trying the
/// side that faces the middle of the screen first.
pub fn plan(target: &Rect, screen: &Rect, caption: (f64, f64)) -> Plan {
    let (cx, cy) = target.center();
    let (mx, my) = screen.center();
    let inward = (my - cy).atan2(mx - cx);
    let turns = [0, 1, -1, 2, -2, 3, -3, 4].map(|step| inward + step as f64 * std::f64::consts::FRAC_PI_4);

    let room = Rect::new(
        screen.x + MARGIN,
        screen.y + MARGIN,
        screen.w - 2.0 * MARGIN,
        screen.h - 2.0 * MARGIN,
    );
    let around = Rect::new(target.x - GAP, target.y - GAP, target.w + 2.0 * GAP, target.h + 2.0 * GAP);
    for angle in turns {
        let mut plan = aim(target, angle, caption, false);
        plan.caption = slide(&plan.caption, &room);
        if room.contains(plan.tail) && plan.caption.overlap(&around) == 0.0 {
            return plan;
        }
    }
    // The target fills the screen, so point at its middle.
    let mut plan = aim(target, inward, caption, true);
    plan.caption = slide(&plan.caption, &room);
    plan
}

fn aim(target: &Rect, angle: f64, (w, h): (f64, f64), at_center: bool) -> Plan {
    let (dx, dy) = (angle.cos(), angle.sin());
    let (cx, cy) = target.center();
    // How far it is from the centre to the edge in this direction.
    let edge = if at_center {
        0.0
    } else {
        (target.w / 2.0 / dx.abs().max(1e-9)).min(target.h / 2.0 / dy.abs().max(1e-9)) + GAP
    };
    let at = |distance: f64| (cx + dx * distance, cy + dy * distance);
    let (tip, tail, middle) = (at(edge), at(edge + LENGTH), at(edge + LENGTH / 2.0));
    let bend = (middle.0 - dy * LENGTH * 0.22, middle.1 + dx * LENGTH * 0.22);
    // Just far enough along for the caption to clear the tail.
    let reach = (w / 2.0 / dx.abs().max(1e-9)).min(h / 2.0 / dy.abs().max(1e-9)) + 8.0;
    let (x, y) = (tail.0 + dx * reach, tail.1 + dy * reach);
    Plan { tail, bend, tip, caption: Rect::new(x - w / 2.0, y - h / 2.0, w, h) }
}

/// Moves a box the shortest distance that puts it inside the room.
fn slide(r: &Rect, room: &Rect) -> Rect {
    let x = r.x.min(room.x + room.w - r.w).max(room.x);
    let y = r.y.min(room.y + room.h - r.h).max(room.y);
    Rect::new(x, y, r.w, r.h)
}

#[cfg(test)]
fn inside(inner: &Rect, outer: &Rect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x + inner.w <= outer.x + outer.w
        && inner.y + inner.h <= outer.y + outer.h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_stays_on_screen_and_off_the_target() {
        let screens = [Rect::new(0., 0., 1920., 1080.), Rect::new(-1440., 200., 1440., 900.)];
        for screen in screens {
            for (w, h) in [(16., 16.), (120., 24.), (600., 30.), (230., 400.)] {
                for column in 0..=20 {
                    for row in 0..=20 {
                        let target = Rect::new(
                            screen.x + (screen.w - w) * column as f64 / 20.0,
                            screen.y + (screen.h - h) * row as f64 / 20.0,
                            w,
                            h,
                        );
                        let p = plan(&target, &screen, (320., 40.));
                        assert!(inside(&p.caption, &screen), "caption off screen for {target:?}");
                        assert!(screen.contains(p.tail) && screen.contains(p.tip), "{target:?}");
                        assert_eq!(p.caption.overlap(&target), 0.0, "caption covers {target:?}");
                        assert!(!target.contains(p.tip), "arrow covers {target:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_target_filling_the_screen_is_pointed_at_in_the_middle() {
        let screen = Rect::new(0., 0., 1920., 1080.);
        assert_eq!(plan(&screen, &screen, (320., 40.)).tip, screen.center());
    }
}
