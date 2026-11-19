'use strict';

// Filtre paneli. Battlelog'un sunucu tarayıcısındaki tüm filtreler burada; seçimler
// Battlelog'a sorgu olarak gönderilir (bkz. Rust tarafındaki Filters), isim araması
// ise listede yerel olarak yapılır.
const Filters = (() => {
  const STORE_KEY = 'bl.filters.v1';
  const OPEN_KEY = 'bl.filters.open.v1';
  const CHECK_KEYS = ['slots', 'gameexpansions', 'gamepresets', 'gameSize', 'gamemodes', 'maps', 'countries'];
  const DEFAULT_OPEN = ['slots', 'gamepresets', 'gamemodes'];

  let onChange = () => {};
  let timer = null;
  let regions = null;   // { bölgeKimliği: [ülke kodları] } — Battlelog'dan gelir
  let value = defaults();
  let open = new Set(DEFAULT_OPEN);

  function defaults() {
    return {
      slots: new Set([16, 1, 2, 4]),            // boş sunucular hariç hepsi
      gameexpansions: new Set(), gamepresets: new Set(), gameSize: new Set(),
      gamemodes: new Set(), maps: new Set(), countries: new Set(),
      premium: null, ranked: null, mapRotation: null, modeRotation: null, password: null,
      settings: {},                             // anahtar -> [en az, en çok]
    };
  }

  /* ---------- kalıcılık ---------- */

  function load() {
    try {
      const saved = JSON.parse(localStorage.getItem(STORE_KEY) || 'null');
      if (saved) {
        for (const k of CHECK_KEYS) if (Array.isArray(saved[k])) value[k] = new Set(saved[k]);
        for (const [k] of DETAILS) if (typeof saved[k] === 'boolean') value[k] = saved[k];
        if (saved.settings && typeof saved.settings === 'object') value.settings = saved.settings;
      }
      const savedOpen = JSON.parse(localStorage.getItem(OPEN_KEY) || 'null');
      if (Array.isArray(savedOpen)) open = new Set(savedOpen);
    } catch (e) { /* bozuk kayıt: varsayılanlarla devam */ }
  }

  function save() {
    try {
      const plain = { settings: value.settings };
      for (const k of CHECK_KEYS) plain[k] = [...value[k]];
      for (const [k] of DETAILS) plain[k] = value[k];
      localStorage.setItem(STORE_KEY, JSON.stringify(plain));
      localStorage.setItem(OPEN_KEY, JSON.stringify([...open]));
    } catch (e) { /* depolama kapalı olabilir */ }
  }

  function changed() {
    save();
    updateBadges();
    clearTimeout(timer);
    timer = setTimeout(() => onChange(), 300);
  }

  /* ---------- çizim ---------- */

  function group(key, title, body) {
    const d = el('details', { class: 'fgroup', dataset: { key }, open: open.has(key) },
      el('summary', {}, el('span', {}, title), el('span', { class: 'badge', hidden: true })),
      body);
    d.addEventListener('toggle', () => {
      if (d.open) open.add(key); else open.delete(key);
      save();
    });
    return d;
  }

  function checkbox(set, id, label, extra, image, cls) {
    return el('label', { class: 'check' + (cls ? ' ' + cls : '') },
      el('input', {
        type: 'checkbox', checked: set.has(id),
        onchange: (e) => { if (e.target.checked) set.add(id); else set.delete(id); (extra || changed)(); },
      }),
      image || null,
      el('span', {}, label));
  }

  function checkGroup(key, title, options, cls) {
    return group(key, title,
      el('div', { class: cls || 'checklist' }, options.map(([id, label]) => checkbox(value[key], id, label))));
  }

  function mapsGroup() {
    const ids = Object.keys(MAPS);
    return group('maps', 'Map', el('div', {}, MAP_GROUPS.map(([prefix, name]) => [
      el('div', { class: 'subhead' }, name),
      el('div', { class: 'checklist' }, ids.filter((id) => id.startsWith(prefix)).map((id) =>
        checkbox(value.maps, id, MAPS[id], null, icon(Assets.map(id, '30x21'), 'map-mini')))),
    ])));
  }

  function detailsGroup() {
    return group('details', 'Details', el('div', { class: 'rows' }, DETAILS.map(([key, label]) =>
      el('label', { class: 'row' }, el('span', {}, label),
        el('select', {
          onchange: (e) => { value[key] = e.target.value === '' ? null : e.target.value === '1'; changed(); },
        },
          el('option', { value: '', selected: value[key] === null }, 'Any'),
          el('option', { value: '1', selected: value[key] === true }, 'Yes'),
          el('option', { value: '0', selected: value[key] === false }, 'No'))))));
  }

  const countryNames = (() => {
    try { return new Intl.DisplayNames(['en'], { type: 'region' }); } catch (e) { return null; }
  })();
  const countryName = (cc) => {
    try { return (countryNames && countryNames.of(cc.toUpperCase())) || cc.toUpperCase(); } catch (e) { return cc.toUpperCase(); }
  };

  function regionsBody() {
    if (!regions) return el('p', { class: 'hint' }, 'Loading regions…');
    const ids = Object.keys(regions).filter((id) => regions[id].length).sort((a, b) => regions[b].length - regions[a].length);
    if (!ids.length) return el('p', { class: 'hint' }, 'Couldn’t load regions.');
    return el('div', {}, ids.map((id) => {
      const list = [...regions[id]].sort((a, b) => countryName(a).localeCompare(countryName(b), 'en'));
      const picked = list.filter((cc) => value.countries.has(cc)).length;
      const all = el('input', {
        type: 'checkbox', checked: picked === list.length,
        onchange: (e) => {
          for (const cc of list) { if (e.target.checked) value.countries.add(cc); else value.countries.delete(cc); }
          renderRegions();
          changed();
        },
      });
      all.indeterminate = picked > 0 && picked < list.length;
      return [
        el('label', { class: 'check subhead' }, all, el('span', {}, REGIONS[id] || 'Region ' + id)),
        el('div', { class: 'checklist indent' }, list.map((cc) =>
          checkbox(value.countries, cc, countryName(cc), () => { renderRegions(); changed(); }))),
      ];
    }));
  }

  function renderRegions() {
    const d = document.querySelector('.fgroup[data-key="countries"]');
    if (d) d.replaceChild(regionsBody(), d.lastElementChild);
  }

  function advancedGroup() {
    const boolRow = ([key, label]) => {
      const cur = value.settings[key];
      return el('label', { class: 'row' }, el('span', {}, label),
        el('select', {
          onchange: (e) => {
            if (e.target.value === '') delete value.settings[key];
            else value.settings[key] = [+e.target.value, +e.target.value];
            changed();
          },
        },
          el('option', { value: '', selected: !cur }, 'Any'),
          el('option', { value: '1', selected: !!cur && cur[0] === 1 }, 'On'),
          el('option', { value: '0', selected: !!cur && cur[0] === 0 }, 'Off')));
    };

    const rangeRow = ([key, label, min, max]) => {
      const cur = value.settings[key];
      const input = (idx, bound) => el('input', {
        type: 'number', min, max, placeholder: String(bound), value: cur ? cur[idx] : null,
        'aria-label': `${label} ${idx ? 'max' : 'min'}`,
      });
      const lo = input(0, min), hi = input(1, max);
      const update = () => {
        const clamp = (v, fallback) => (v === '' || Number.isNaN(+v) ? fallback : Math.min(max, Math.max(min, Math.round(+v))));
        const a = clamp(lo.value, min), b = clamp(hi.value, max);
        // Battlelog gibi: varsayılan aralıktan farklıysa filtreye eklenir.
        if (a === min && b === max) delete value.settings[key];
        else value.settings[key] = [Math.min(a, b), Math.max(a, b)];
        changed();
      };
      lo.addEventListener('change', update);
      hi.addEventListener('change', update);
      return el('div', { class: 'row range' }, el('span', {}, label), el('span', { class: 'range-inputs' }, lo, '–', hi));
    };

    return group('settings', 'Advanced settings', el('div', { class: 'rows' },
      ADVANCED_BOOL.map(boolRow), el('div', { class: 'subhead' }, 'Value ranges'), ADVANCED_RANGE.map(rangeRow)));
  }

  function render() {
    $('filter-groups').replaceChildren(
      checkGroup('slots', 'Free slots', FREE_SLOTS),
      checkGroup('gamepresets', 'Preset', Object.entries(PRESETS).map(([id, label]) => [+id, label])),
      checkGroup('gamemodes', 'Mode', MODE_LIST),
      mapsGroup(),
      group('gameexpansions', 'Game / expansion', el('div', { class: 'checklist' }, EXPANSIONS.map(([id, label]) =>
        checkbox(value.gameexpansions, id, label, null, icon(Assets.expansionLogo(id), 'exp-logo', label), 'logo')))),
      checkGroup('gameSize', 'Game size', GAME_SIZES, 'checklist cols'),
      detailsGroup(),
      group('countries', 'Region', regionsBody()),
      advancedGroup(),
    );
    updateBadges();
  }

  function activeCount(key) {
    if (key === 'details') return DETAILS.filter(([k]) => value[k] !== null).length;
    if (key === 'settings') return Object.keys(value.settings).length;
    if (key === 'slots') return value.slots.size === FREE_SLOTS.length ? 0 : value.slots.size;
    return value[key].size;
  }

  function updateBadges() {
    document.querySelectorAll('.fgroup').forEach((d) => {
      const n = activeCount(d.dataset.key);
      const badge = d.querySelector('.badge');
      badge.hidden = n === 0;
      badge.textContent = String(n);
    });
  }

  /* ---------- dışa açık ---------- */

  return {
    init(callback) {
      onChange = callback;
      load();
      render();
    },
    /** Görsel ön eki geldikten sonra paneli yeniden çizer. */
    redraw() {
      render();
    },
    setRegions(map) {
      regions = map || {};
      renderRegions();
    },
    reset() {
      value = defaults();
      render();
      renderRegions();
      changed();
    },
    /** Rust tarafındaki `Filters` yapısıyla aynı biçim. */
    payload() {
      const p = { settings: Object.entries(value.settings).map(([k, [a, b]]) => [k, a, b]) };
      for (const k of CHECK_KEYS) p[k] = [...value[k]];
      for (const [k] of DETAILS) p[k] = value[k];
      return p;
    },
  };
})();
