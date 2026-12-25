// What Wherezit answered on these screens: the name it picked and that thing's box, in the window's 740 by 625 points.
const DOCK = { screen: "displays", name: "Desktop & Dock", box: [17, 430, 127, 24] };
const APPEARANCE = { screen: "displays", name: "Appearance", box: [17, 398, 102, 24] };
const ASKS = [
  { words: "How do I switch to light mode?", steps: [APPEARANCE, { screen: "appearance", name: "Light", box: [472, 74, 74, 66] }] },
  { words: "How do I hide the Dock?", steps: [DOCK, { screen: "dock", name: "hide and show the Dock", box: [674, 341, 36, 16] }] },
  { words: "How do I turn my screen sideways?", steps: [{ screen: "displays", name: "Rotation", box: [260, 497, 54, 12] }] },
  { words: "How do I change the refresh rate?", steps: [{ screen: "displays", name: "Refresh rate", box: [262, 451, 76, 12] }] },
  { words: "How do I stop icons bouncing when an app opens?", steps: [{ screen: "displays", name: "General", box: [17, 334, 77, 24] }],
    wrong: "This one is wrong. The setting is under Desktop & Dock, called “Animate opening applications”." },
];
const PAGES = { displays: "Displays", dock: "Desktop & Dock", appearance: "Appearance" };
const [W, H] = [740, 625];

const stage = document.querySelector("#stage");
const image = stage.querySelector("img");
const said = document.querySelector("#said");
for (const name in PAGES) new Image().src = `${name}.png`;

function point({ name, box: [x, y, w, h] }) {
  // Comes from the side with more room and stops just short of the target.
  const left = x + w / 2 > W / 2;
  const up = y > H * 0.7;
  const tip = left ? [x - 14, y + h / 2] : [x + w + 14, y + h / 2];
  const tail = [tip[0] + (left ? -120 : 120), tip[1] + (up ? -84 : 84)];
  const bend = [tail[0] + (left ? 18 : -18), tip[1] + (up ? -8 : 8)];
  const back = Math.atan2(bend[1] - tip[1], bend[0] - tip[0]);
  const side = (turn) => `${tip[0] + 17 * Math.cos(back + turn)} ${tip[1] + 17 * Math.sin(back + turn)}`;
  const arrow = `M${tail}Q${bend} ${tip}M${side(0.6)}L${tip}L${side(-0.6)}`;
  const ring = `x="${x - 4}" y="${y - 4}" width="${w + 8}" height="${h + 8}" rx="7" pathLength="1"`;
  stage.insertAdjacentHTML("beforeend", `<svg viewBox="0 0 ${W} ${H}" aria-hidden="true">
    <rect ${ring} stroke="#fff" stroke-width="5"/><rect ${ring} stroke="#ff541f" stroke-width="2.5"/>
    <path d="${arrow}" pathLength="1" stroke="#fff" stroke-width="11"/><path d="${arrow}" pathLength="1" stroke="#ff541f" stroke-width="6"/></svg>
    <span class="say" aria-hidden="true"></span><button class="hit" type="button"></button>`);
  const say = stage.querySelector(".say");
  say.textContent = `Click ${name}`;
  say.style.left = `${(tail[0] / W) * 100}%`;
  if (up) say.style.bottom = `${(1 - (tail[1] - 10) / H) * 100}%`;
  else say.style.top = `${((tail[1] + 10) / H) * 100}%`;
  const hit = stage.querySelector(".hit");
  hit.setAttribute("aria-label", `Click ${name}`);
  Object.assign(hit.style, { left: `${((x - 6) / W) * 100}%`, top: `${((y - 6) / H) * 100}%`, width: `${((w + 12) / W) * 100}%`, height: `${((h + 12) / H) * 100}%` });
  return hit;
}

function show(ask, at) {
  stage.querySelectorAll("svg, .say, .hit").forEach((old) => old.remove());
  const step = ask.steps[at];
  if (!step) {
    said.textContent = "That’s it.";
    return;
  }
  image.src = `${step.screen}.png`;
  image.alt = `The ${PAGES[step.screen]} page of System Settings on a Mac`;
  const hit = point(step);
  said.textContent = ask.wrong ?? (ask.steps.length === 1 ? "The answer is on this page." : at ? "Step 2: this is the setting." : "Step 1: click it to see what comes next.");
  hit.onclick = () => (ask.wrong ? null : show(ask, at + 1));
  if (at) hit.focus({ preventScroll: true });
}

const asks = document.querySelector("#asks");
for (const ask of ASKS) {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = ask.words;
  button.onclick = () => {
    for (const other of asks.children) other.setAttribute("aria-pressed", other === button);
    show(ask, 0);
    // On a phone the window is below the questions.
    stage.scrollIntoView({ block: "nearest" });
  };
  asks.append(button);
}
asks.firstChild.setAttribute("aria-pressed", true);
show(ASKS[0], 0);

document.querySelector(".command button").onclick = async ({ target }) => {
  await navigator.clipboard.writeText(document.querySelector(".command code").textContent);
  target.textContent = "Copied";
  setTimeout(() => (target.textContent = "Copy"), 1500);
};
