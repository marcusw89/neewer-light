// Shows the View that Rust returns and reports input. Nothing is decided here.
const { invoke } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);
const names = document.querySelectorAll('.name');
let view;

async function act(type, ...args) {
  // serde reads one argument as a value and several as a list
  const message = args.length ? { type, args: args.length === 1 ? args[0] : args } : { type };
  show(await invoke('act', { message }));
}

const el = (tag, className, text) => Object.assign(document.createElement(tag), { className, textContent: text ?? '' });
const rgb = (c) => `rgb(${c.join()})`;

/** Keep `parent` at `items.length` children, updating in place so a drag is not cut short. */
function list(parent, items, make, update) {
  while (parent.children.length > items.length) parent.lastChild.remove();
  while (parent.children.length < items.length) parent.append(make());
  items.forEach((item, i) => update(parent.children[i], item));
}

function makeSlider() {
  const card = el('section', 'card');
  const row = el('div', 'row');
  const less = el('button', 'step', '−');
  const more = el('button', 'step', '+');
  const input = el('input');
  input.type = 'range';
  input.addEventListener('input', () => act('slide', card.dataset.key, Number(input.value)));
  less.addEventListener('click', () => act('slide', card.dataset.key, Math.max(input.value - 1, 0)));
  more.addEventListener('click', () => act('slide', card.dataset.key, Number(input.value) + 1));
  row.append(less, input, more);
  card.append(el('span', 'value'), row);
  return card;
}

function updateSlider(card, s) {
  card.dataset.key = s.key;
  card.querySelector('.value').textContent = s.text;
  const input = card.querySelector('input');
  input.min = s.low;
  input.max = s.high;
  input.value = s.value;
  input.setAttribute('aria-label', s.title);
  // a gradient, or a row of blocks lit up to the value
  const at = (s.value - s.low) / Math.max(1, s.high - s.low) * 100;
  const gap = 100 / Math.min(20, s.high - s.low + 1);
  input.style.setProperty('--track', s.track.length
    ? `linear-gradient(to right, ${s.track.map(rgb).join()})`
    : `repeating-linear-gradient(to right, transparent 0 ${gap - 1}%, var(--panel) ${gap - 1}% ${gap}%), linear-gradient(to right, #86dcf5 ${at}%, var(--control) ${at}%)`);
}

function show(v) {
  view = v;
  const effects = v.page === 'Scene';
  const presets = v.page === 'Presets';
  for (const button of $('rail').children) {
    button.classList.toggle('chosen', button.dataset.page === v.page);
    button.hidden = (button.dataset.page === 'Hsi' && !v.can_hsi) || (button.dataset.page === 'Scene' && !v.can_scene);
  }
  $('heading').textContent = v.heading;
  $('power').checked = v.on;
  $('power-text').textContent = v.on ? 'On' : 'Off';
  list($('lamps'), v.lamps, () => {
    const button = el('button');
    button.addEventListener('click', () => act('lamp', button.dataset.address));
    return button;
  }, (button, lamp) => {
    button.dataset.address = lamp.address;
    button.textContent = lamp.label;
    button.className = lamp.on ? 'pill chosen' : 'pill';
  });

  $('side').hidden = $('beside').hidden = presets;
  $('presets-page').hidden = !presets;
  $('wheel-card').hidden = v.page !== 'Hsi';
  $('tiles').hidden = !effects;
  $('preview').hidden = effects;

  const radius = 110;
  const angle = v.hue * Math.PI / 180;
  $('marker').style.left = `${120 + Math.cos(angle) * radius * v.sat / 100}px`;
  $('marker').style.top = `${120 - Math.sin(angle) * radius * v.sat / 100}px`;
  $('wheel').setAttribute('aria-label', `Colour wheel: hue ${v.hue}, saturation ${v.sat}`);

  list($('sliders'), v.sliders, makeSlider, updateSlider);
  list($('tiles'), v.tiles, () => {
    const button = el('button');
    button.addEventListener('click', () => act('pick', Number(button.dataset.number)));
    button.append(el('i', 'icon'), el('span'));
    return button;
  }, (button, tile) => {
    button.dataset.number = tile.number;
    button.className = tile.chosen ? 'tile chosen' : 'tile';
    button.children[0].textContent = tile.icon;
    button.children[1].textContent = tile.title;
  });

  $('use').textContent = v.use_label;
  $('swatch').style.background = rgb(v.preview);
  $('preview-text').textContent = v.preview_text;

  const select = $('preset');
  // rebuilt only on change, so an open list is left alone
  if (select.dataset.all !== JSON.stringify(v.presets)) {
    select.dataset.all = JSON.stringify(v.presets);
    select.replaceChildren(new Option('Choose a preset', ''), ...v.presets.map((name) => new Option(name, name)));
  }
  select.value = v.selected;

  list($('list'), v.presets, () => {
    const button = el('button');
    button.append(el('i', 'icon', '\u{E2DC}'), el('span'));
    button.addEventListener('click', () => choose(button.dataset.name, 'select'));
    button.addEventListener('dblclick', () => choose(button.dataset.name, 'use_preset'));
    return button;
  }, (button, name) => {
    button.dataset.name = name;
    button.className = name === v.selected ? 'chosen' : '';
    button.children[1].textContent = name;
  });
  $('delete').textContent = v.confirming ? 'Confirm delete' : 'Delete';

  $('status').textContent = v.status;
  $('dot').style.background = v.connected ? '#4ad28a' : '#f0b44c';
}

function choose(name, how) {
  names.forEach((input) => { input.value = name; });
  act(how, name);
}

for (const button of $('rail').children) button.addEventListener('click', () => act('open', button.dataset.page));
$('power').addEventListener('change', () => act('power', $('power').checked));
$('find').addEventListener('click', () => act('find'));
$('use').addEventListener('click', () => act('use'));
$('preset').addEventListener('change', () => $('preset').value && choose($('preset').value, 'use_preset'));
$('apply').addEventListener('click', () => act('use_preset', view.selected));
$('delete').addEventListener('click', () => act('delete'));
for (const form of document.forms) {
  form.addEventListener('submit', (event) => {
    event.preventDefault();
    act('save', form.querySelector('.name').value);
  });
}
names.forEach((input) => input.addEventListener('input', () => names.forEach((other) => { other.value = input.value; })));

const wheel = $('wheel');
function point(event) {
  const box = wheel.getBoundingClientRect();
  act('wheel', event.clientX - box.left - box.width / 2, event.clientY - box.top - box.height / 2, 110);
}
wheel.addEventListener('pointerdown', (event) => { wheel.setPointerCapture(event.pointerId); point(event); });
wheel.addEventListener('pointermove', (event) => { if (wheel.hasPointerCapture(event.pointerId)) point(event); });
wheel.addEventListener('keydown', (event) => {
  const step = { ArrowLeft: [5, 0], ArrowRight: [-5, 0], ArrowUp: [0, 5], ArrowDown: [0, -5] }[event.key];
  if (step) { event.preventDefault(); act('nudge', ...step); }
});

act('tick');
setInterval(() => act('tick'), 200);
