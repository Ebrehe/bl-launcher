'use strict';

// Asker sayfası: genel bakış, silahlar (ve her silahın kendi sayfası), araçlar (ve sayfaları),
// kilitler (Unlock Progression).
const Soldier = (() => {
  // Battlelog kit kimlikleri -> [ad, dosya adı]
  const KITS = [[1, 'Assault', 'assault'], [2, 'Engineer', 'engineer'], [32, 'Support', 'support'], [8, 'Recon', 'recon']];
  const KIT_BY_NAME = { assault: 1, engineer: 2, support: 32, recon: 8, general: 64 };

  const WEAPON_CATS = {
    'Assault rifles': 'Assault rifles', Carbines: 'Carbines', 'Machine guns': 'Machine guns',
    'Sniper rifles': 'Sniper rifles', 'Sub machine guns': 'Submachine guns',
    Shotguns: 'Shotguns', 'Handheld weapons': 'Handguns', Launchers: 'Launchers', 'Weapons All': 'Other',
  };
  const VEHICLE_CATS = {
    'Main Battle Tanks': 'Main battle tanks', 'Infantry Fighting Vehicle': 'Infantry fighting vehicles',
    'Tank Destroyers': 'Tank destroyers', 'Anti Air': 'Mobile anti-air', 'Mobile Artillery': 'Mobile artillery',
    Transport: 'Transport', 'Jeep XP5 AA Jeeps': 'AA jeeps', 'Air Jet Fighter': 'Jet fighters',
    'Air Jet Attack': 'Attack jets', 'Air Helicopter Attack': 'Attack helicopters',
    'Air Helicopter Scout': 'Scout helicopters', Air: 'Other aircraft',
    'Weapon Stationary AA': 'Stationary AA', 'Weapon Stationary AT': 'Stationary AT',
  };
  const SCORE_PARTS = [
    ['sc_general', 'Combat'], ['sc_objective', 'Objective'], ['sc_vehicle', 'Vehicle'], ['sc_squad', 'Squad'],
    ['sc_team', 'Team'], ['sc_award', 'Awards'], ['sc_bonus', 'Bonus'], ['sc_unlock', 'Unlocks'],
  ];
  const MODE_RESULTS = [
    ['Conquest', 'conquestWins', 'conquestLosses'], ['Rush', 'rushWins', 'rushLosses'],
    ['Team Deathmatch', 'tdmWins', 'tdmLosses'], ['Squad Rush', 'squadRushWins', 'squadRushLosses'],
    ['Squad Deathmatch', 'squadDMWins', 'squadDMLosses'],
  ];
  const EXTRA = [
    ['revives', 'Revives'], ['heals', 'Heals'], ['repairs', 'Repairs'], ['resupplies', 'Resupplies'],
    ['killAssists', 'Kill assists'], ['suppressionAssists', 'Suppression assists'], ['vehiclesDestroyed', 'Vehicles destroyed'],
    ['dogtagsTaken', 'Dog tags taken'], ['avengerKills', 'Avenger kills'], ['saviorKills', 'Savior kills'],
    ['nemesisKills', 'Nemesis kills'], ['nemesisStreak', 'Best nemesis streak'], ['killStreakBonus', 'Best kill streak'],
    ['flagCaptures', 'Flag captures'], ['flagDefend', 'Flag defends'], ['mcomDestroy', 'M-COMs destroyed'],
    ['mcomDefendKills', 'M-COM defend kills'], ['longestHeadshot', 'Longest headshot (m)'],
  ];
  const RANGES = { BF3_ID_P_RANGE_SHORT: 'Short', BF3_ID_P_RANGE_MEDIUM: 'Medium', BF3_ID_P_RANGE_LONG: 'Long' };
  const UNLOCK_KINDS = {
    weaponAddonUnlock: 'Weapon attachment', weaponUnlock: 'Weapon', vehicleAddonUnlock: 'Vehicle upgrade',
    soldierSpecializationUnlock: 'Specialization', appearanceUnlock: 'Camo', campaignWeaponUnlock: 'Weapon',
    dogTagUnlock: 'Dog tag', battlepackUnlock: 'Battlepack', kitItemUnlock: 'Gadget',
  };

  const st = {
    tab: 'overview',
    detail: null,           // { type: 'weapon' | 'vehicle', key }
    persona: null,          // { id, name }
    data: { overview: null, weapons: null, vehicles: null, unlocks: null, assignments: null, awards: null, dogtags: null, loadout: null, activity: null },
    loading: {}, error: {},
    strings: {},
    weaponCat: '', weaponKit: 0, hideUnused: true,
    dtPick: null,           // künye seçimi: { basic, advanced } (kaydedilmemiş)
    lo: null,               // loadout düzenlemesi: { kit, draft, dirty, saving }
    expansions: new Set(),  // hesabın sahip olduğu paketler (Premium = 1024…)
    sort: { weapons: { key: 'kills', dir: -1 }, vehicles: { key: 'kills', dir: -1 } },
  };

  /* ---------- biçimlendirme ve görseller ---------- */

  const num = (n, digits = 0) => (n == null || Number.isNaN(+n) ? '—'
    : Number(n).toLocaleString('en-US', { minimumFractionDigits: digits, maximumFractionDigits: digits }));
  const pct = (x, digits = 1) => (x == null || !Number.isFinite(+x) ? '—' : num(x, digits) + ' %');
  const ratio = (a, b) => (b ? a / b : a ? Infinity : null);
  const time = (sec) => {
    const s = Math.max(0, Math.round(+sec || 0));
    const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60);
    return h ? `${num(h)}h ${m}m` : `${m}m`;
  };
  const tr = (sid, fallback) => (sid && st.strings[sid]) || fallback || '';
  const vehicleName = (v) => tr(v.nameSID, String(v.name || '').replace(/^Vehicle\s+/i, ''));
  const vehicleCat = (c) => { const k = String(c || '').replace(/^Vehicle\s+/i, ''); return VEHICLE_CATS[k] || VEHICLE_CATS[c] || k; };
  const bar = (percent, cls) => el('span', { class: 'bar ' + (cls || '') }, el('span', { style: `width:${Math.max(0, Math.min(100, +percent || 0))}%` }));

  /** Sırayla dener; hiçbiri yüklenmezse görsel kendini kaldırır. */
  function pic(sources, cls, alt) {
    const list = sources.filter(Boolean).map(cached);
    if (!list.length) return null;
    const img = document.createElement('img');
    img.className = cls;
    img.alt = alt || '';
    img.loading = 'lazy';
    img.draggable = false;
    let i = 0;
    img.addEventListener('error', () => { if (++i < list.length) img.src = list[i]; else img.remove(); });
    img.src = list[0];
    return img;
  }
  const P = () => Assets.prefix ? Assets.prefix + '/public/profile/bf3' : '';
  const premiumLogo = () => (Assets.prefix ? Assets.prefix + '/public/base/shared/header-menu-premium.png' : '');
  /** "Expansion / Premium" gibi lisans kilitlerinde Premium logosu */
  const licenseBadge = () => el('span', { class: 'license-badge' }, pic([premiumLogo()], 'premium-logo', 'Premium'), 'Expansion / Premium');
  const itemUrl = (image, size) => (image && P() ? `${P()}/stats/items_${size}/${image}.png` : '');
  const item = (image, size, cls, alt) => pic([itemUrl(image, size)], cls || 'item-img', alt);
  const kitIcon = (file) => pic([P() && `${P()}/kit-icon-${file}.png`], 'kit-icon');
  const portrait = (file, size) => pic([P() && `${P()}/soldier/${size}/bf3-us-${file}.png`], 'portrait portrait-' + size);
  /** Rütbe görseli: Battlelog'un karma tablosu (ranks.js). size: 64 | 128 | 256 */
  function rankImage(rank, size) {
    const r = +rank || 0;
    const key = r < 46 ? 'r' + r : r <= 145 ? 'ss' + (r - 45) : 'ss100';
    const idx = { 64: 1, 128: 2, 256: 3 }[size];
    const hash = typeof RANK_HASHES !== 'undefined' && RANK_HASHES[key] && RANK_HASHES[key][idx];
    return pic([hash && `https://d34ymitoc1pg7m.cloudfront.net/bf3/ranks/${size}x${size}/${key}-${hash}.png`], 'rank-img rank-' + size, 'Rank ' + r);
  }
  const stars = (n, progress) => el('span', { class: 'stars', title: `${num(n)} service stars, ${num(progress)}% to the next` },
    el('span', { class: 'star-count' }, '★ ' + num(n)), bar(progress));

  /* ---------- yükleme ---------- */

  const LOADERS = {
    overview: (id) => invoke('soldier_overview', { personaId: id }),
    weapons: (id) => invoke('soldier_weapons', { personaId: id }),
    vehicles: (id) => invoke('soldier_vehicles', { personaId: id }),
    unlocks: (id) => invoke('soldier_unlocks', { personaId: id }),
    awards: (id) => invoke('soldier_awards', { personaId: id }),
    assignments: async (id) => invoke('soldier_assignments', { personaId: id, personaName: st.persona.name, userId: await userId(id) }),
    dogtags: async (id) => invoke('soldier_dogtags', { personaId: id, personaName: st.persona.name, userId: await userId(id) }),
    loadout: async (id) => invoke('soldier_loadout', { personaId: id, personaName: st.persona.name, userId: await userId(id) }),
    activity: (id) => invoke('game_activity', { personaId: id, personaName: st.persona.name }),
  };
  const NEEDS = {
    overview: ['overview'], vehicles: ['vehicles'], unlocks: ['unlocks', 'weapons', 'vehicles'],
    assignments: ['assignments'], awards: ['awards'], dogtags: ['dogtags'],
    loadout: ['loadout', 'weapons', 'assignments', 'awards', 'overview'], activity: ['activity'],
    // silah sayfasındaki eklenti kilitleri görev ve rütbe bilgisini de kullanır
    weapons: ['weapons', 'assignments', 'awards', 'overview'],
  };

  /** Görev ve künye adresleri hesabın kullanıcı kimliğini de ister; genel bakıştan gelir. */
  async function userId(id) {
    if (!st.data.overview) st.data.overview = await LOADERS.overview(id);
    const u = st.data.overview && st.data.overview.user && st.data.overview.user.userId;
    if (!u) throw new Error('User id not found');
    return String(u);
  }

  async function load(kind, force) {
    if (!st.persona || st.loading[kind] || (st.data[kind] && !force)) return;
    const id = st.persona.id;
    st.loading[kind] = true;
    render();
    try {
      const data = await LOADERS[kind](id);
      if (st.persona && st.persona.id === id) { st.data[kind] = data; st.error[kind] = ''; }
    } catch (err) {
      st.error[kind] = String(err);
    } finally {
      st.loading[kind] = false;
    }
    render();
  }
  const loadTab = (tab, force) => NEEDS[tab].forEach((k) => load(k, force));

  async function loadStrings() {
    try { st.strings = await invoke('bf3_strings'); render(); } catch (e) { /* adlar İngilizce görünür */ }
  }

  function openDetail(type, key) {
    st.detail = { type, key };
    render();
    const box = $('view-soldier');
    if (box) box.scrollTop = 0;
  }

  /* ---------- genel bakış ---------- */

  function statCard(label, value, sub) {
    return el('div', { class: 'stat' }, el('span', { class: 'stat-label' }, label),
      el('span', { class: 'stat-value' }, value), sub ? el('span', { class: 'stat-sub' }, sub) : null);
  }

  function renderOverview() {
    const d = st.data.overview;
    const s = d.stats || {};
    const cur = d.currentRank || {}, next = d.nextRank;
    const score = +s.rankScore || +s.score || 0;
    const span = next ? (+next.pointsNeeded - +cur.pointsNeeded) : 0;
    const progress = next && span > 0 ? ((score - +cur.pointsNeeded) / span) * 100 : 100;
    const rankName = (r) => tr(r && r.name);
    const kd = ratio(+s.kills || 0, +s.deaths || 0);
    const games = (+s.numWins || 0) + (+s.numLosses || 0);
    const favKit = KITS.slice().sort((a, b) => (+(s.kitTimes || {})[b[0]] || 0) - (+(s.kitTimes || {})[a[0]] || 0))[0];

    const kitCards = KITS.map(([id, label, file]) => {
      const share = +(s.kitTimesInPercentage || {})[id] || 0;
      return el('div', { class: 'kit-card' + (favKit[0] === id ? ' fav' : '') },
        portrait(file, 'm'),
        el('div', { class: 'kit-info' },
          el('span', { class: 'kit-name' }, kitIcon(file), label),
          el('span', { class: 'kit-big' }, num((s.kitScores || {})[id]), el('small', {}, ' points')),
          el('span', { class: 'dim' }, `${time((s.kitTimes || {})[id])} · ${pct(share, 0)}`),
          bar(share, 'wide'),
          stars((s.serviceStars || {})[id], (s.serviceStarsProgress || {})[id])));
    });

    const scoreTotal = SCORE_PARTS.reduce((n, [k]) => n + (+s[k] || 0), 0);
    const scoreRows = SCORE_PARTS.filter(([k]) => +s[k]).map(([k, label]) => el('div', { class: 'score-row' },
      el('span', {}, label), bar(scoreTotal ? (s[k] / scoreTotal) * 100 : 0, 'wide'), el('span', { class: 'num' }, num(s[k]))));

    const modes = MODE_RESULTS.filter(([, w, l]) => +s[w] || +s[l]).map(([name, w, l]) => {
      const total = (+s[w] || 0) + (+s[l] || 0);
      return el('div', { class: 'score-row' }, el('span', {}, name),
        el('span', { class: 'num' }, `${num(s[w])} W / ${num(s[l])} L`),
        el('span', { class: 'num dim' }, total ? pct((s[w] / total) * 100, 0) : '—'));
    });

    return [
      el('section', { class: 'card soldier-head' },
        portrait(favKit[2], 'l'),
        rankImage(s.rank, 128),
        el('div', { class: 'soldier-id' },
          el('h1', {}, st.persona.name || (d.user && d.user.username) || 'Soldier'),
          el('p', { class: 'rank-name' }, `RANK ${num(s.rank)}` + (rankName(cur) ? ' · ' + rankName(cur) : '')),
          el('div', { class: 'rank-progress' },
            bar(progress, 'wide'),
            next ? rankImage(next.level, 64) : null),
          el('p', { class: 'dim' }, next
            ? `${num(score)} / ${num(next.pointsNeeded)} points · ${num(+next.pointsNeeded - score)} to the next rank (${rankName(next) || 'Rank ' + next.level})`
            : `${num(score)} points · highest rank`),
          d.banned ? el('p', { class: 'detail-error' }, 'This soldier is banned on Battlelog.') : null)),

      el('div', { class: 'stat-grid' },
        statCard('Score / min', num(s.scorePerMinute)),
        statCard('K/D', kd === Infinity ? '∞' : num(kd, 2), `${num(s.kills)} kills · ${num(s.deaths)} deaths`),
        statCard('Accuracy', pct(s.accuracy), `${num(s.shotsHit)} / ${num(s.shotsFired)} shots`),
        statCard('Time played', time(s.timePlayed), `${num(s.numRounds)} rounds`),
        statCard('Wins', games ? pct((s.numWins / games) * 100, 0) : '—', `${num(s.numWins)} W / ${num(s.numLosses)} L`),
        statCard('Skill', s.skill != null ? num(s.skill, 0) : '—', s.quitPercentage != null ? `Quit rate: ${pct(s.quitPercentage, 0)}` : null)),

      el('section', { class: 'card' }, el('h2', {}, 'Classes'), el('div', { class: 'kit-cards' }, kitCards)),

      (d.topWeapons || []).length ? el('section', { class: 'card' }, el('h2', {}, 'Top weapons'),
        el('div', { class: 'top-weapons' }, d.topWeapons.map((w) => el('button', {
          class: 'top-weapon', title: 'Open weapon page',
          onclick: () => { st.tab = 'weapons'; loadTab('weapons'); openDetail('weapon', w.slug); },
        },
          item(w.image, '147x88'),
          el('span', { class: 'tw-name' }, w.name),
          el('span', { class: 'dim' }, `${num(w.kills)} kills · ${time(w.timeEquipped)}`),
          stars(w.serviceStars, w.serviceStarsProgress))))) : null,

      el('div', { class: 'two-cols' },
        el('section', { class: 'card' }, el('h2', {}, 'Score breakdown'), scoreRows.length ? scoreRows : el('p', { class: 'dim' }, 'No data')),
        el('section', { class: 'card' }, el('h2', {}, 'Game mode results'), modes.length ? modes : el('p', { class: 'dim' }, 'No game mode results yet'))),

      el('section', { class: 'card' }, el('h2', {}, 'Other'),
        el('div', { class: 'extra' }, EXTRA.filter(([k]) => s[k] != null).map(([k, label]) =>
          el('div', { class: 'extra-row' }, el('span', { class: 'dim' }, label),
            el('span', { class: 'num' }, num(s[k], k === 'longestHeadshot' ? 1 : 0)))))),
    ];
  }

  /* ---------- listeler ---------- */

  function sortBy(kind, list, getters) {
    const { key, dir } = st.sort[kind];
    const g = getters[key];
    return list.sort((a, b) => {
      const x = g(a), y = g(b);
      return (x < y ? -1 : x > y ? 1 : 0) * dir || String(a.name).localeCompare(String(b.name));
    });
  }

  function th(kind, key, label, cls) {
    const s = st.sort[kind];
    return el('th', {
      class: cls || '', 'data-sort-local': key, 'data-dir': s.key === key ? (s.dir > 0 ? 'asc' : 'desc') : '',
      onclick: () => {
        if (s.key === key) s.dir *= -1; else st.sort[kind] = { key, dir: key === 'name' ? 1 : -1 };
        render();
      },
    }, label);
  }

  const hideToggle = () => el('label', { class: 'check' },
    el('input', { type: 'checkbox', checked: st.hideUnused, onchange: (e) => { st.hideUnused = e.target.checked; render(); } }),
    el('span', {}, 'Hide unused'));

  /* Açılma koşulları. Battlelog bir öğeyi koşullarından herhangi biri sağlanınca açar;
     verideki tamamlanma alanları boş geldiği için burada hesaplanır. */

  // Battlelog'un licenseToExpansion tablosu: lisans -> paket
  const LICENSE_TO_EXPANSION = {
    b2k: 512, premium: 1024, premium_xp4: 1024, xp2: 2048, xp2_ks: 1024, xp3: 4096, xp3_ks: 1024,
    xp4: 8192, xp4_ks: 1024, xp5: 16384, xp5_ks: 1024,
  };

  function assignmentDone(code) {
    const trees = (st.data.assignments || {}).trees || [];
    for (const t of trees) for (const m of (t.lines || []).flat()) if (m.code === code) return +m.completion >= 100;
    const aw = st.data.awards;
    if (aw) for (const a of [...(aw.ribbons || []), ...(aw.medals || [])]) if (a.code === code) return +a.times > 0;
    return null;   // bilinmiyor
  }

  /** Tek bir koşul sağlanıyor mu? true / false / null (bilinmiyor) */
  function requirementMet(r, kills) {
    switch (r.type) {
      case 'weapon': return +r.needed ? (+kills || 0) >= +r.needed : true;
      case 'license': {
        const exp = LICENSE_TO_EXPANSION[r.license];
        return exp ? st.expansions.has(exp) : false;   // "pack" lisansları ayrı satın alınan kısayollar
      }
      case 'award': return r.code ? assignmentDone(String(r.code).replace(/_\d+$/, '')) : null;
      case 'rank': return st.data.overview ? (+(st.data.overview.stats || {}).rank || 0) >= +r.needed : null;
      default: return null;
    }
  }

  /** Koşul listesinden açık mı ve kullanıcıya gösterilecek açıklama. */
  function requirementsState(reqs, kills) {
    if (!reqs || !reqs.length) return { done: true, percent: 100, text: 'Unlocked by default' };
    const results = reqs.map((r) => ({ r, met: requirementMet(r, kills) }));
    const ok = results.find((x) => x.met === true);
    const kill = results.find((x) => x.r.type === 'weapon' && +x.r.needed);
    if (ok) {
      const how = { license: 'Unlocked by expansion', award: 'Unlocked by assignment', weapon: 'Unlocked', rank: 'Unlocked by rank' }[ok.r.type] || 'On';
      return { done: true, percent: 100, text: kill && ok.r.type === 'weapon' ? `${num(Math.min(+kills || 0, +kill.r.needed))} / ${num(kill.r.needed)} kills` : how };
    }
    if (kill) {
      const have = +kills || 0;
      return { done: false, percent: (have / +kill.r.needed) * 100, text: `${num(Math.min(have, +kill.r.needed))} / ${num(kill.r.needed)} kills` };
    }
    const lic = results.find((x) => x.r.type === 'license');
    if (lic) return { done: false, percent: null, text: 'Requires expansion / Premium', license: true };
    const award = results.find((x) => x.r.type === 'award');
    if (award) {
      const code = String(award.r.code || '').replace(/_\d+$/, '');
      const m = ((st.data.assignments || {}).trees || []).flatMap((t) => (t.lines || []).flat()).find((x) => x.code === code);
      return { done: false, percent: m ? +m.completion : null, text: m ? `Assignment: ${tr(m.nameSID, code)} (${num(m.completion)}%)` : 'Unlocked by an assignment' };
    }
    return { done: null, percent: null, text: '' };
  }

  /** Bir eklentinin durumu: { done, percent, text } */
  function attachmentState(a, w) {
    return requirementsState(a.reqs || (a.type ? [{ type: a.type, code: a.code, needed: a.needed }] : []), w.kills);
  }

  function weaponUnlockCount(w) {
    const list = (w.attachments || []).filter((a) => (a.reqs || []).length || (a.type === 'weapon' && +a.needed));
    return { done: list.filter((a) => attachmentState(a, w).done === true).length, total: list.length };
  }

  function renderWeapons() {
    const d = st.data.weapons;
    const q = state.query.trim().toLowerCase();
    const all = d.weapons || [];
    const cats = [...new Set(all.map((w) => w.category))].sort((a, b) => (WEAPON_CATS[a] || a).localeCompare(WEAPON_CATS[b] || b, 'en'));
    let list = all.filter((w) => (!st.weaponCat || w.category === st.weaponCat)
      && (!st.weaponKit || +w.kit === st.weaponKit)
      && (!st.hideUnused || +w.kills || +w.timeEquipped)
      && (!q || String(w.name).toLowerCase().includes(q)));
    list = sortBy('weapons', list, {
      name: (w) => String(w.name).toLowerCase(), kills: (w) => +w.kills || 0, headshots: (w) => +w.headshots || 0,
      accuracy: (w) => +w.accuracy || 0, time: (w) => +w.timeEquipped || 0,
      stars: (w) => (+w.serviceStars || 0) * 100 + (+w.serviceStarsProgress || 0),
      unlocks: (w) => { const c = weaponUnlockCount(w); return c.total ? c.done / c.total : -1; },
    });

    const gadgets = (d.gadgets || []).filter((g) => (g.performances || []).some((p) => +p.stat));
    const kitChip = (kit, label, file) => el('button', {
      class: 'chip kit-chip', 'aria-pressed': String(st.weaponKit === kit), 'data-tip': label,
      onclick: () => { st.weaponKit = kit; render(); },
    }, file ? kitIcon(file) : null, label);
    const main = [
      el('div', { class: 'toolbar' },
        el('div', { class: 'chips' }, el('span', { class: 'dim small-caps' }, 'Class'),
          kitChip(0, 'All'), KITS.map(([id, label, file]) => kitChip(id, label, file)), kitChip(64, 'General')),
        hideToggle()),
      el('div', { class: 'toolbar' },
        el('div', { class: 'chips' },
          el('button', { class: 'chip', 'aria-pressed': String(!st.weaponCat), onclick: () => { st.weaponCat = ''; render(); } }, 'All'),
          cats.map((c) => el('button', { class: 'chip', 'aria-pressed': String(st.weaponCat === c), onclick: () => { st.weaponCat = c; render(); } }, WEAPON_CATS[c] || c)))),
      el('table', { class: 'stats-table clickable' },
        el('thead', {}, el('tr', {}, el('th', { class: 'col-img' }), th('weapons', 'name', 'Weapon'), th('weapons', 'kills', 'Kills', 'num'),
          th('weapons', 'headshots', 'Headshot', 'num'), th('weapons', 'accuracy', 'Accuracy', 'num'), th('weapons', 'time', 'Time', 'num'),
          th('weapons', 'unlocks', 'Attachments'), th('weapons', 'stars', 'Service stars'))),
        el('tbody', {}, list.map((w) => {
          const c = weaponUnlockCount(w);
          return el('tr', { tabindex: '0', onclick: () => openDetail('weapon', w.slug), onkeydown: (e) => { if (e.key === 'Enter') openDetail('weapon', w.slug); } },
            el('td', { class: 'col-img' }, item(w.image, '79x43')),
            el('td', {}, el('div', { class: 'two-line' }, el('span', { class: 'ellip' }, w.name), el('span', { class: 'ellip dim' }, WEAPON_CATS[w.category] || w.category))),
            el('td', { class: 'num' }, num(w.kills)),
            el('td', { class: 'num' }, num(w.headshots)),
            el('td', { class: 'num' }, +w.shotsFired ? pct((+w.accuracy || 0) * 100) : '—'),
            el('td', { class: 'num' }, time(w.timeEquipped)),
            el('td', {}, c.total ? el('span', { class: 'stars' }, el('span', { class: 'dim' }, `${c.done}/${c.total}`), bar((c.done / c.total) * 100)) : el('span', { class: 'dim' }, '—')),
            el('td', {}, stars(w.serviceStars, w.serviceStarsProgress)));
        }))),
      list.length ? null : el('p', { class: 'friends-empty' }, 'No weapon matches this selection.'),
      gadgets.length ? el('section', { class: 'card' }, el('h2', {}, 'Ekipmanlar'),
        el('div', { class: 'gadgets' }, gadgets.map((g) => el('div', { class: 'gadget', 'data-tip': tr(g.descSID) },
          item(g.image, '147x88'),
          el('div', { class: 'two-line' },
            el('span', { class: 'tw-name' }, tr(g.nameSID, g.slug)),
            el('span', { class: 'dim' }, g.performances.filter((p) => +p.stat).map((p) => `${num(p.stat)} ${p.name}`).join(' · '))))))) : null,
    ];
    return el('div', { class: 'split' }, el('div', { class: 'split-main' }, main), kitProgressPanel(d));
  }

  /** Bir kilidin ilerlemesi için kısa metin ("Score" Battlelog'da sınıf puanı demek). */
  function progressText(by) {
    if (!by) return '';
    if (by.done) return 'Unlocked';
    if (by.type === 'license') return 'Expansion / Premium';
    if (by.type === 'award') return 'Unlocked by an assignment';
    if (by.type === 'rank') return `Rank ${num(by.actual)} / ${num(by.needed)}`;
    if (by.type === 'weapon') return `${num(by.actual)} / ${num(by.needed)} kills`;
    return by.needed ? `${num(by.actual)} / ${num(by.needed)} points` : pct(by.completion, 0);
  }

  function progressItem(u) {
    const by = u.by || {};
    const done = !!by.done || +by.completion >= 100;
    return el('div', { class: 'prog-item' + (done ? ' taken' : ''), 'data-tip': [tr(u.name, u.id), tr(u.desc), progressText(by)].filter(Boolean).join('\n') },
      item(u.image, '79x43'), done ? null : bar(by.completion));
  }

  function progressGroup(iconNode, label, list) {
    const taken = list.filter((u) => (u.by || {}).done || +(u.by || {}).completion >= 100).length;
    return el('div', { class: 'prog-group' },
      el('div', { class: 'prog-head' }, iconNode, el('span', { class: 'kit-name' }, label), el('span', { class: 'dim' }, `${taken}/${list.length}`)),
      el('div', { class: 'prog-items' }, list.map(progressItem)));
  }

  /** Silahlar sekmesinin yanındaki "Unlock Progression" paneli (sitedeki gibi sınıflara göre). */
  function kitProgressPanel(d) {
    const ku = d.kitUnlocks || {};
    const groups = KITS.filter(([id]) => (ku[id] || []).length).map(([id, label, file]) => progressGroup(kitIcon(file), label, ku[id]));
    if ((ku[64] || []).length) groups.push(progressGroup(null, 'General', ku[64]));
    if ((d.specUnlocks || []).length) groups.push(progressGroup(null, 'Specializations', d.specUnlocks));
    return el('aside', { class: 'card side-panel' }, el('h2', {}, 'Unlock Progression'), groups);
  }

  /** Araçlar sekmesinin yanındaki "Unlock Progression" paneli (araç kategorilerine göre). */
  function vehicleProgressPanel(d) {
    const cu = d.categoryUnlocks || {};
    const cats = Object.keys(cu).filter((c) => cu[c].length).sort((a, b) => vehicleCat(a).localeCompare(vehicleCat(b), 'en'));
    const sample = (cat) => ((d.vehicles || []).find((v) => v.category === cat) || {}).image;
    return el('aside', { class: 'card side-panel' }, el('h2', {}, 'Unlock Progression'),
      cats.map((c) => progressGroup(item(sample(c), '79x43', 'item-img prog-cat-img'), vehicleCat(c), cu[c])));
  }

  function renderVehicles() {
    const q = state.query.trim().toLowerCase();
    let list = (st.data.vehicles.vehicles || []).filter((v) => (!st.hideUnused || +v.kills || +v.timeIn)
      && (!q || vehicleName(v).toLowerCase().includes(q)));
    list = sortBy('vehicles', list, {
      name: (v) => vehicleName(v).toLowerCase(), kills: (v) => +v.kills || 0, destroyed: (v) => +v.destroyXinY || 0,
      time: (v) => +v.timeIn || 0, stars: (v) => (+v.serviceStars || 0) * 100 + (+v.serviceStarsProgress || 0),
    });
    const main = [
      el('div', { class: 'toolbar' }, el('span', {}), hideToggle()),
      el('table', { class: 'stats-table clickable' },
        el('thead', {}, el('tr', {}, el('th', { class: 'col-img' }), th('vehicles', 'name', 'Vehicle'), th('vehicles', 'kills', 'Kills', 'num'),
          th('vehicles', 'destroyed', 'Destroyed', 'num'), th('vehicles', 'time', 'Time', 'num'), el('th', {}, 'Upgrades'), th('vehicles', 'stars', 'Service stars'))),
        el('tbody', {}, list.map((v) => {
          const u = v.unlocks || [];
          const done = u.filter((x) => x.by && x.by.done).length;
          return el('tr', { tabindex: '0', onclick: () => openDetail('vehicle', v.guid), onkeydown: (e) => { if (e.key === 'Enter') openDetail('vehicle', v.guid); } },
            el('td', { class: 'col-img' }, item(v.image, '79x43')),
            el('td', {}, el('div', { class: 'two-line' }, el('span', { class: 'ellip' }, vehicleName(v)), el('span', { class: 'ellip dim' }, vehicleCat(v.category)))),
            el('td', { class: 'num' }, num(v.kills)),
            el('td', { class: 'num' }, num(v.destroyXinY)),
            el('td', { class: 'num' }, time(v.timeIn)),
            el('td', {}, u.length ? el('span', { class: 'stars' }, el('span', { class: 'dim' }, `${done}/${u.length}`), bar((done / u.length) * 100)) : el('span', { class: 'dim' }, '—')),
            el('td', {}, stars(v.serviceStars, v.serviceStarsProgress)));
        }))),
      list.length ? null : el('p', { class: 'friends-empty' }, 'No vehicle matches this selection.'),
    ];
    return el('div', { class: 'split' }, el('div', { class: 'split-main' }, main), vehicleProgressPanel(st.data.vehicles));
  }

  /* ---------- detay sayfaları ---------- */

  function unlockTile(image, name, desc, stateInfo) {
    const cls = stateInfo.done === true ? ' done' : stateInfo.done === false ? ' locked' : '';
    return el('div', { class: 'unlock-tile' + cls, 'data-tip': [name, desc, stateInfo.text].filter(Boolean).join('\n') },
      el('div', { class: 'unlock-img' }, pic([itemUrl(image, '90x54'), itemUrl(image, '79x43')], 'item-img'), stateInfo.done === true ? el('span', { class: 'unlock-check' }, '✓') : null),
      el('span', { class: 'unlock-name' }, name),
      stateInfo.percent != null && stateInfo.done !== true ? bar(stateInfo.percent, 'wide') : null,
      stateInfo.license ? licenseBadge() : el('span', { class: 'dim unlock-sub' }, stateInfo.text));
  }

  function backButton() {
    return el('button', { class: 'btn btn-ghost btn-small back', onclick: () => { st.detail = null; render(); } }, '← Back to list');
  }

  function renderWeaponDetail(w) {
    const wd = w.weaponData || {};
    const name = tr(w.nameSID, w.name);
    const big = [w.bigImage, String(w.image || '').replace(/_(american|russian)$/, ''), w.image];
    const modes = [wd.fireModeAuto && 'Auto', wd.fireModeBurst && 'Burst', wd.fireModeSingle && 'Single'].filter(Boolean).join(' · ');
    const hsPct = +w.kills ? ((+w.headshots || 0) / +w.kills) * 100 : null;
    const kpm = +w.timeEquipped ? (+w.kills || 0) / (+w.timeEquipped / 60) : null;
    const atts = (w.attachments || []).map((a) => ({ a, s: attachmentState(a, w) }));
    const order = (x) => (x.s.done === false ? 0 : x.s.done === true ? 2 : 1);
    atts.sort((x, y) => order(x) - order(y) || (+x.a.needed || 0) - (+y.a.needed || 0));
    const c = weaponUnlockCount(w);
    const nextAtt = atts.find((x) => x.s.done === false);

    return [
      backButton(),
      el('section', { class: 'card item-hero' },
        el('div', { class: 'item-hero-img' }, pic(big.map((b) => itemUrl(b, '512x308')).concat(itemUrl(w.image, '147x88')), 'hero-img', name)),
        el('div', { class: 'item-hero-info' },
          el('p', { class: 'rank-name' }, (WEAPON_CATS[w.category] || w.category || '').toUpperCase()),
          el('h1', {}, name),
          tr(w.descSID) ? el('p', { class: 'item-desc' }, tr(w.descSID)) : null,
          el('div', { class: 'specs' },
            modes ? el('div', {}, el('span', { class: 'dim' }, 'Fire mode'), el('span', {}, modes)) : null,
            wd.rateOfFire ? el('div', {}, el('span', { class: 'dim' }, 'Rate of fire'), el('span', {}, wd.rateOfFire + ' RPM')) : null,
            wd.ammo ? el('div', {}, el('span', { class: 'dim' }, 'Ammo'), el('span', {}, wd.ammo)) : null,
            wd.range ? el('div', {}, el('span', { class: 'dim' }, 'Range'), el('span', {}, RANGES[wd.range] || tr(wd.range, wd.range))) : null),
          stars(w.serviceStars, w.serviceStarsProgress))),
      el('div', { class: 'stat-grid' },
        statCard('Kills', num(w.kills)),
        statCard('Headshot', num(w.headshots), hsPct != null ? pct(hsPct) + ' oran' : null),
        statCard('Accuracy', +w.shotsFired ? pct((+w.accuracy || 0) * 100) : '—', `${num(w.shotsHit)} / ${num(w.shotsFired)} shots`),
        statCard('Time used', time(w.timeEquipped)),
        statCard('Kills / min', kpm != null ? num(kpm, 2) : '—'),
        statCard('Attachments', c.total ? `${c.done} / ${c.total}` : '—', nextAtt ? `Next: ${tr(nextAtt.a.name, nextAtt.a.id)}` : null)),
      atts.length ? el('section', { class: 'card' }, el('h2', {}, `Attachments (${atts.length})`),
        el('div', { class: 'unlock-grid' }, atts.map(({ a, s }) => unlockTile(a.image, tr(a.name, a.id), tr(a.desc), s)))) : null,
    ];
  }

  function vehicleUnlockState(by) {
    if (!by) return { done: null, percent: null, text: '' };
    if (by.done) return { done: true, percent: 100, text: 'Unlocked' };
    if (by.type === 'license') return { done: null, percent: null, text: 'Expansion / Premium', license: true };
    const needed = +by.needed, have = +by.actual || 0;
    return { done: false, percent: by.completion, text: needed ? `${num(have)} / ${num(needed)} points` : pct(by.completion, 0) };
  }

  function renderVehicleDetail(v) {
    const name = vehicleName(v);
    const unlocks = (v.unlocks || []).map((u) => ({ u, s: vehicleUnlockState(u.by) }));
    const done = unlocks.filter((x) => x.s.done === true).length;
    return [
      backButton(),
      el('section', { class: 'card item-hero' },
        el('div', { class: 'item-hero-img' }, pic([itemUrl(v.image, '512x308'), itemUrl(v.image, '147x88')], 'hero-img', name)),
        el('div', { class: 'item-hero-info' },
          el('p', { class: 'rank-name' }, vehicleCat(v.category).toUpperCase()),
          el('h1', {}, name),
          tr(v.descSID) ? el('p', { class: 'item-desc' }, tr(v.descSID)) : null,
          stars(v.serviceStars, v.serviceStarsProgress))),
      el('div', { class: 'stat-grid' },
        statCard('Kills', num(v.kills)),
        statCard('Destroyed', num(v.destroyXinY)),
        statCard('Time used', time(v.timeIn)),
        statCard('Upgrades', unlocks.length ? `${done} / ${unlocks.length}` : '—')),
      unlocks.length ? el('section', { class: 'card' }, el('h2', {}, `Upgrades (${unlocks.length})`),
        el('div', { class: 'unlock-grid' }, unlocks.map(({ u, s }) => unlockTile(u.image, tr(u.name, u.id), tr(u.desc), s)))) : null,
    ];
  }

  /* ---------- kilitler ---------- */

  function upcomingText(u) {
    const by = u.by || {};
    const parent = u.parent && (tr(u.parent.name) || '');
    switch (by.type) {
      case 'weapon': return `${num(by.actual)} / ${num(by.needed)} kills` + (parent ? ` · ${parent}` : '');
      case 'rank': return `Rank ${num(by.actual)} / ${num(by.needed)}`;
      case 'bucket': return `${num(by.actual)} / ${num(by.needed)} points` + (parent ? ` · ${parent}` : '');
      case 'award': return 'Unlocked by an assignment';
      case 'license': return 'Expansion / Premium';
      default: return by.needed ? `${num(by.actual)} / ${num(by.needed)}` : '';
    }
  }

  function progressCard(iconNode, label, taken, total) {
    return el('div', { class: 'prog-card' }, iconNode,
      el('div', { class: 'prog-info' },
        el('span', { class: 'kit-name' }, label),
        bar(total ? (taken / total) * 100 : 0, 'wide'),
        el('span', { class: 'dim' }, `${num(taken)} / ${num(total)} unlocked`)));
  }

  function renderUnlocks() {
    const parts = [];
    const wp = st.data.weapons;
    if (wp && wp.kitProgress) {
      const kp = wp.kitProgress;
      const cards = KITS.filter(([, , f]) => kp[f]).map(([, label, f]) => progressCard(portrait(f, 's'), label, kp[f].taken, kp[f].total));
      if (kp.general) cards.push(progressCard(null, 'General', kp.general.taken, kp.general.total));
      if (wp.specProgress) cards.push(progressCard(null, 'Specializations', wp.specProgress.taken, wp.specProgress.total));
      parts.push(el('section', { class: 'card' }, el('h2', {}, 'Class unlocks'), el('div', { class: 'prog-grid' }, cards)));
    }

    const up = st.data.unlocks;
    if (up) {
      const list = (up.unlocks || []).slice().sort((a, b) => (+(b.by || {}).completion || 0) - (+(a.by || {}).completion || 0));
      parts.push(el('section', { class: 'card' }, el('h2', {}, `Upcoming unlocks (${list.length})`),
        list.length ? el('div', { class: 'upcoming' }, list.map((u) => {
          const kitFile = (KITS.find(([id]) => id === +u.kit) || [])[2];
          return el('div', { class: 'upcoming-row' },
            el('div', { class: 'upcoming-img' }, item(u.image, '147x88'),
              u.parent && u.parent.image ? item(u.parent.image, '79x43', 'item-img parent-img') : null),
            el('div', { class: 'upcoming-info' },
              el('span', { class: 'dim small-caps' }, [UNLOCK_KINDS[u.kind] || 'Unlock', kitFile ? ' · ' + (KITS.find(([, , f]) => f === kitFile) || [])[1] : ''].join('')),
              el('span', { class: 'tw-name' }, tr(u.name, u.id)),
              el('span', { class: 'dim' }, upcomingText(u))),
            el('div', { class: 'upcoming-prog' }, bar((u.by || {}).completion, 'wide'), el('span', { class: 'num' }, pct((u.by || {}).completion, 0))));
        })) : el('p', { class: 'dim' }, 'No upcoming unlocks.')));
    } else if (st.error.unlocks) parts.push(el('p', { class: 'detail-error' }, st.error.unlocks));

    const vh = st.data.vehicles;
    if (vh && vh.categoryProgress) {
      const cats = Object.entries(vh.categoryProgress).sort((a, b) => vehicleCat(a[0]).localeCompare(vehicleCat(b[0]), 'en'));
      const sample = (cat) => ((vh.vehicles || []).find((v) => v.category === cat) || {}).image;
      parts.push(el('section', { class: 'card' }, el('h2', {}, 'Vehicle unlocks'),
        el('div', { class: 'prog-grid' }, cats.map(([cat, p]) => progressCard(item(sample(cat), '79x43'), vehicleCat(cat), p.taken, p.total)))));
    }
    return parts.length ? parts : [el('p', { class: 'friends-empty' }, 'Loading unlocks…')];
  }

  /* ---------- görevler ---------- */

  const EXPANSION_NAMES = { 0: 'Battlefield 3', 512: 'Back to Karkand', 1024: 'Premium', 2048: 'Close Quarters', 4096: 'Armored Kill', 8192: 'Aftermath', 16384: 'End Game' };
  const criteriaValue = (n, unit) => (unit === 'time_hours' ? time(n) : num(n));

  function rewardLine(r) {
    return el('div', { class: 'reward' }, item(r.image, '79x43'),
      el('div', { class: 'two-line' }, el('span', { class: 'dim small-caps' }, UNLOCK_KINDS[r.kind] || 'Reward'), el('span', {}, tr(r.name, r.id))));
  }

  /** byCode: görev kodu -> görev (bağımlılık adlarını bulmak için) */
  function missionCard(m, exp, byCode) {
    const done = +m.completion >= 100;
    const crit = m.criteria || [];
    // Önce bitirilmesi gereken görevler (Battlelog'da ok ile gösterilir)
    const pending = (m.deps || []).map((c) => byCode[c]).filter((x) => x && +x.completion < 100);
    const locked = !done && pending.length > 0;
    return el('div', { class: 'mission' + (done ? ' done' : '') + (locked ? ' locked' : '') },
      el('div', { class: 'mission-img' },
        pic([P() && `${P()}/assignments/${exp}/${m.image}.jpg`], 'mission-pic', tr(m.nameSID)),
        done ? el('span', { class: 'unlock-check' }, '✓') : null,
        locked ? el('span', { class: 'mission-lock' }, '🔒') : null),
      el('div', { class: 'mission-body' },
        el('span', { class: 'tw-name' }, tr(m.nameSID, m.code)),
        (m.deps || []).length ? el('span', { class: 'mission-dep' + (locked ? ' pending' : '') },
          (locked ? 'Finish first: ' : 'Previous assignment: ') + m.deps.map((c) => tr((byCode[c] || {}).nameSID, c)).join(', ')) : null,
        el('div', { class: 'stars' }, bar(m.completion, 'wide'), el('span', { class: 'num' }, pct(m.completion, 0))),
        el('ul', { class: 'criteria' }, crit.map((c) => {
          const ok = +c.completion >= 100 || (+c.needed && +c.actual >= +c.needed);
          return el('li', { class: ok ? 'ok' : '' },
            el('span', {}, tr(c.descSID, '')),
            el('span', { class: 'num' }, `${criteriaValue(Math.min(+c.actual || 0, +c.needed || 0), c.unit)} / ${criteriaValue(c.needed, c.unit)}`));
        })),
        (m.rewards || []).length ? el('div', { class: 'rewards' }, m.rewards.map(rewardLine)) : null));
  }

  function renderAssignments() {
    const trees = st.data.assignments.trees || [];
    if (!trees.length) return el('p', { class: 'friends-empty' }, 'No assignments found.');
    const byCode = {};
    for (const t of trees) for (const m of (t.lines || []).flat()) byCode[m.code] = m;
    return trees.map((t) => {
      const lines = t.lines || [];
      const missions = lines.flat();
      // Zincirli paketlerde (Back to Karkand, Close Quarters) her satır: görev → sonraki görev
      const chained = lines.length > 1;
      const body = chained
        ? el('div', { class: 'mission-chains' }, lines.map((line) => el('div', { class: 'mission-chain' },
          line.map((m, i) => [i ? el('div', { class: 'chain-arrow', 'aria-hidden': 'true' }, '➜') : null, missionCard(m, t.expansion, byCode)]))))
        : el('div', { class: 'missions' }, missions.map((m) => missionCard(m, t.expansion, byCode)));
      return el('section', { class: 'card' },
        el('div', { class: 'tree-head' },
          pic([+t.expansion === 1024 ? premiumLogo() : Assets.expansionLogo(t.expansion)], 'exp-logo'),
          el('h2', { lang: 'en' }, EXPANSION_NAMES[t.expansion] || 'Expansion ' + t.expansion),
          el('span', { class: 'dim' }, `${num(t.completed)} / ${num(t.count || missions.length)} completed`),
          bar(missions.length ? ((+t.completed || 0) / (+t.count || missions.length)) * 100 : 0, 'wide')),
        body);
    });
  }

  /* ---------- ödüller ---------- */

  function awardTile(a, group) {
    const taken = +a.times > 0;
    const dir = group === 'medals' ? 'medals' : 'ribbons';
    const progress = taken ? 100 : (+a.needed ? ((+a.actual || 0) / +a.needed) * 100 : +a.progress || 0);
    const how = tr(a.descSID);
    const status = taken ? `Earned ${num(a.times)} times` : (+a.needed ? `Progress: ${num(a.actual)} / ${num(a.needed)}` : '');
    return el('div', {
      class: 'award' + (taken ? ' taken' : ' locked'),
      'data-tip': [tr(a.nameSID, a.code), how && 'How to earn: ' + how, status].filter(Boolean).join('\n'),
    },
      el('div', { class: 'award-img ' + dir }, pic([P() && `${P()}/stats/${dir}/s/${a.image}.png`], 'award-pic', tr(a.nameSID)),
        taken ? el('span', { class: 'award-count' }, '×' + num(a.times)) : null),
      el('span', { class: 'award-name' }, tr(a.nameSID, a.code)),
      taken ? null : el('div', { class: 'award-prog' }, bar(progress, 'wide'),
        el('span', { class: 'dim' }, +a.needed ? `${num(a.actual)} / ${num(a.needed)}` : pct(progress, 0))));
  }

  function renderAwards() {
    const d = st.data.awards;
    const sortAwards = (list) => list.slice().sort((a, b) => (+b.times || 0) - (+a.times || 0)
      || ((+b.actual || 0) / (+b.needed || 1)) - ((+a.actual || 0) / (+a.needed || 1)));
    const section = (title, list, group) => {
      const taken = list.filter((a) => +a.times > 0).length;
      return el('section', { class: 'card' },
        el('div', { class: 'tree-head' }, el('h2', {}, title), el('span', { class: 'dim' }, `${taken} / ${list.length} earned`), bar(list.length ? (taken / list.length) * 100 : 0, 'wide')),
        el('div', { class: 'award-grid ' + group }, sortAwards(list).map((a) => awardTile(a, group))));
    };
    return [
      (d.upcoming || []).length ? el('section', { class: 'card' }, el('h2', {}, 'Coming up'),
        el('div', { class: 'award-grid medals' }, d.upcoming.map((a) => awardTile(a, String(a.code || '').startsWith('m') ? 'medals' : 'ribbons')))) : null,
      section('Ribbons', d.ribbons || [], 'ribbons'),
      section('Medals', d.medals || [], 'medals'),
    ];
  }

  /* ---------- künyeler ---------- */

  const DT_CATS = [
    ['DTC_Weapons', 'Weapon'], ['DTC_Ranks', 'Rank'], ['DTC_ServiceStars', 'Service stars'],
    ['DTC_Ribbons', 'Ribbon'], ['DTC_Medals', 'Medal'], ['DTC_Misc', 'Misc'],
  ];
  const DT_SIZES = { 56: ['56x32', 0], 61: ['61x42', 1], 128: ['128x74', 2], 256: ['256x148', 3] };

  function dogtagImage(image, size) {
    if (typeof DOGTAG_HASHES === 'undefined') return null;
    const name = DOGTAG_HASHES[image] ? image : 'dta001';
    const [dim, idx] = DT_SIZES[size];
    const hash = DOGTAG_HASHES[name] && DOGTAG_HASHES[name][idx];
    return pic([hash && `https://d34ymitoc1pg7m.cloudfront.net/bf3/dogtags/${dim}/${name}-${hash}.png`], 'dogtag-pic dt-' + size);
  }

  /** Battlelog'daki gibi: sol künyenin üstünde takım etiketi ve asker adı yazar. */
  function dogtagWithName(image, size, name, clanTag) {
    const lines = [clanTag ? `[${clanTag}]` : null, name].filter(Boolean);
    return el('div', { class: 'dt-named dt-named-' + size },
      dogtagImage(image, size),
      el('span', { class: 'dt-text' + (String(name || '').length > 13 ? ' long' : '') }, lines.map((l) => el('span', {}, l))));
  }

  const dtEntry = (slot, index) => (typeof DOGTAGS !== 'undefined' && DOGTAGS[slot][index]) || null;

  async function saveDogtags() {
    const d = st.data.dogtags, pick = st.dtPick;
    if (!d || !pick || pick.saving) return;
    pick.saving = true;
    render();
    try {
      await invoke('save_dogtags', {
        personaId: st.persona.id, personaName: st.persona.name, clanTag: d.personaClanTag || '',
        basic: pick.basic, advanced: pick.advanced,
      });
      st.dtPick = null;
      setStatus('Dog tags saved', 'ok');
      await load('dogtags', true);
      const now = st.data.dogtags || {};
      if ((now.basic || {}).index !== pick.basic || (now.advanced || {}).index !== pick.advanced) {
        setStatus('Battlelog saved the dog tags but the change isn\'t visible yet; press Refresh in a moment.', 'error');
      }
    } catch (err) {
      pick.saving = false;
      setStatus('Couldn’t save dog tags: ' + err, 'error');
      render();
    }
  }

  function renderDogtags() {
    const d = st.data.dogtags;
    const unlocked = { basic: new Set((d.unlockedDogTagsIndices || {}).basic || []), advanced: new Set((d.unlockedDogTagsIndices || {}).advanced || []) };
    const cur = { basic: (d.basic || {}).index, advanced: (d.advanced || {}).index };
    const sel = st.dtPick || cur;
    const changed = st.dtPick && (st.dtPick.basic !== cur.basic || st.dtPick.advanced !== cur.advanced);
    const shown = (slot) => {
      const e = dtEntry(slot, sel[slot]);
      return e ? { image: e.i, nameSID: e.n } : (d[slot] || {});
    };
    const equipped = (slot) => {
      const t = shown(slot);
      return el('div', { class: 'dt-equipped' + (st.dtPick && sel[slot] !== cur[slot] ? ' changed' : '') },
        slot === 'basic' ? dogtagWithName(t.image, 256, st.persona.name, d.personaClanTag) : dogtagImage(t.image, 256),
        el('span', { class: 'tw-name' }, tr(t.nameSID, t.image)),
        el('span', { class: 'dim' }, slot === 'basic' ? 'Left dog tag' : 'Right dog tag'));
    };

    const parts = [el('section', { class: 'card' }, el('h2', {}, 'Equipped dog tags'),
      el('div', { class: 'dt-pair' }, equipped('basic'), equipped('advanced')),
      !isOwn() ? null : el('div', { class: 'dt-actions' },
        el('span', { class: 'dim' }, changed ? 'Change not saved yet.' : 'Click an unlocked dog tag below to change (left tags go to the left slot, right tags to the right slot).'),
        changed ? el('button', { class: 'btn', onclick: () => { st.dtPick = null; render(); } }, 'Cancel') : null,
        changed ? el('button', { class: 'btn btn-primary', disabled: !!st.dtPick.saving, onclick: saveDogtags }, st.dtPick.saving ? 'Saving…' : 'Save') : null))];

    const seen = Object.values((d.seenDogTags || {}).basic || {}).concat(Object.values((d.seenDogTags || {}).advanced || {}));
    if (seen.length) {
      parts.push(el('section', { class: 'card' }, el('h2', {}, `Collected enemy dog tags (${seen.length})`),
        el('div', { class: 'seen-tags' }, seen.sort((a, b) => (+b.timestamp || 0) - (+a.timestamp || 0)).map((t) =>
          el('div', { class: 'seen-tag' },
            dogtagImage(((t.isAdvanced ? DOGTAGS.advanced : DOGTAGS.basic)[t.index] || {}).i, 61),
            el('div', { class: 'two-line' },
              el('span', { class: 'tw-name' }, (t.clanTag ? `[${t.clanTag}] ` : '') + (t.name || '—')),
              el('span', { class: 'dim' }, `${num(t.counter)}×` + (t.timestamp ? ' · ' + new Date(t.timestamp * 1000).toLocaleDateString('en-US') : ''))))))));
    }

    if (typeof DOGTAGS !== 'undefined') {
      const all = [];
      for (const slot of ['basic', 'advanced']) {
        for (const [idx, t] of Object.entries(DOGTAGS[slot])) {
          const open = unlocked[slot].has(+idx);
          if (t.h && !open) continue;                     // açılana kadar gizli
          if (st.dtOnlyUnlocked && !open) continue;
          all.push({ ...t, slot, idx: +idx, open });
        }
      }
      const totalOpen = unlocked.basic.size + unlocked.advanced.size;
      parts.push(el('div', { class: 'toolbar' },
        el('span', { class: 'dim' }, `${num(totalOpen)} dog tags unlocked`),
        el('label', { class: 'check' }, el('input', { type: 'checkbox', checked: !!st.dtOnlyUnlocked, onchange: (e) => { st.dtOnlyUnlocked = e.target.checked; render(); } }),
          el('span', {}, 'Unlocked only'))));
      const choose = (t) => {
        if (!t.open || !isOwn()) return;
        st.dtPick = { ...(st.dtPick || cur), [t.slot]: t.idx };
        render();
        const box = $('view-soldier');
        if (box) box.scrollTop = 0;
      };
      for (const [cat, label] of DT_CATS) {
        const list = all.filter((t) => t.c === cat).sort((a, b) => (b.open - a.open));
        if (!list.length) continue;
        const open = list.filter((t) => t.open).length;
        parts.push(el('section', { class: 'card' },
          el('div', { class: 'tree-head' }, el('h2', {}, label), el('span', { class: 'dim' }, `${open} / ${list.length}`), bar((open / list.length) * 100, 'wide')),
          el('div', { class: 'dt-grid' }, list.map((t) => el('button', {
            class: 'dt' + (t.open ? '' : ' locked') + (sel[t.slot] === t.idx ? ' selected' : ''),
            disabled: !t.open,
            'data-tip': [tr(t.n), tr(t.d), t.open ? (t.slot === 'basic' ? 'Click to use as left dog tag' : 'Click to use as right dog tag') : 'Locked'].filter(Boolean).join('\n'),
            onclick: () => choose(t),
          },
            t.slot === 'basic' ? dogtagWithName(t.i, 128, st.persona.name, d.personaClanTag) : dogtagImage(t.i, 128),
            el('span', { class: 'dt-name' }, tr(t.n, t.i)))))));
      }
    }
    return parts;
  }

  /* ---------- loadout ---------- */

  const SLOT_LABELS = { primary: 'Primary', secondary: 'Secondary', gadget1: 'Gadget 1', gadget2: 'Gadget 2', specialization: 'Specialization' };
  const ACC_SLOTS = { 0: 'Optic', 1: 'Underslung rail', 2: 'Barrel / side rail', 3: 'Camo' };
  const SOLDIER_SLOT = { primary: 'ID_M_SOLDIER_PRIMARY', secondary: 'ID_M_SOLDIER_SECONDARY', gadget1: 'ID_M_SOLDIER_GADGET1', gadget2: 'ID_M_SOLDIER_GADGET2' };
  const VEHICLE_SLOTS = { active: 'Active', passive: 'Passive', stance: 'Weapon', 'pilot active': 'Pilot: active', 'pilot passive': 'Pilot: passive', 'pilot stance': 'Pilot: weapon', 'gunner active': 'Gunner: active', 'gunner passive': 'Gunner: passive', 'gunner stance': 'Gunner: weapon' };

  /** Battlelog'un loadout'unun kopyası; düzenlemeler burada tutulur. */
  function loadoutDraft() {
    const lo = st.data.loadout;
    if (!st.lo || st.lo.base !== lo) {
      const c = lo.current || {};
      const acc = {};
      for (const [guid, slots] of (Array.isArray(c.accessories) ? c.accessories : Object.entries(c.accessories || {}))) acc[guid] = { ...slots };
      st.lo = { base: lo, kit: (st.lo && st.lo.kit) || 1, kits: JSON.parse(JSON.stringify(c.kits || {})), accessories: acc, vehicles: JSON.parse(JSON.stringify(c.vehicles || {})), dirty: false, picker: null, saving: false };
    }
    return st.lo;
  }

  /** Silah ve ekipmanların açık olup olmadığı: Battlelog'un kuralı + istatistikler. */
  /** Battlelog'a kayıtlı (değiştirilmemiş) loadout'ta bu eklenti takılı mı? */
  function equippedAccessory(weaponGuid, id) {
    const c = ((st.data.loadout || {}).current || {}).accessories || [];
    for (const [guid, slots] of (Array.isArray(c) ? c : Object.entries(c))) {
      if (guid === weaponGuid && Object.values(slots || {}).includes(id)) return true;
    }
    return false;
  }

  /** Kayıtlı loadout'ta herhangi bir sınıfta takılı mı? */
  function equippedItem(guid) {
    const kits = ((st.data.loadout || {}).current || {}).kits || {};
    return Object.values(kits).some((k) => Object.values(k || {}).includes(guid));
  }

  function isUnlocked(entry) {
    if (!entry) return false;
    if (entry.startedWith || +entry.completion >= 100) return true;
    if (equippedItem(entry.guid)) return true;
    // Paket lisansı, görev ya da rütbe koşullarından biri sağlanıyorsa
    if ((entry.req || []).some((r) => r.type !== 'weapon' && r.type !== 'bucket' && requirementMet(r, 0) === true)) return true;
    const ws = st.data.weapons;
    if (ws) {
      const stat = (ws.weapons || []).find((w) => w.guid === entry.guid);
      if (stat && (+stat.kills > 0 || +stat.timeEquipped > 0)) return true;
      for (const list of Object.values(ws.kitUnlocks || {})) {
        const u = list.find((x) => x.id === entry.guid);
        if (u && u.by && (u.by.done || +u.by.completion >= 100)) return true;
      }
    }
    return false;
  }

  function accessoryUnlocked(acc, weaponGuid) {
    if (/^ID_P_ANAME_NO/.test(acc.id) || acc.id === 'ID_P_ANAME_DEFAULTCAMO') return true;   // "yok" seçenekleri
    if (+acc.completion >= 100) return true;
    // Kayıtlı loadout'ta takılıysa açıktır (oyun kilitli bir eklentiyi taktırmaz).
    if (equippedAccessory(weaponGuid, acc.id)) return true;
    const stat = ((st.data.weapons || {}).weapons || []).find((w) => w.guid === weaponGuid);
    return requirementsState(acc.req, stat && stat.kills).done === true;
  }

  function loadoutOptions(slot, kit) {
    const lo = st.data.loadout;
    if (slot === 'specialization') return (lo.specs || []).map((s) => ({ key: s.guid, name: tr(s.nameSID, s.slug), image: s.image, desc: tr(s.descSID), open: true }));
    const out = [];
    const ws = (lo.weapons || []).filter((w) => w.slot === SOLDIER_SLOT[slot] && (+w.kit === kit || +w.kit === 64 || slot === 'secondary'));
    for (const w of ws) out.push({ key: w.guid, name: tr(w.nameSID, w.name), image: w.image, open: isUnlocked(w), weapon: w });
    if (slot === 'gadget1' || slot === 'gadget2') {
      for (const g of (lo.kititems || {})[kit] || []) {
        if (g.slot && g.slot !== SOLDIER_SLOT[slot]) continue;
        out.push({ key: g.guid, name: tr(g.nameSID, g.slug), image: g.image, desc: tr(g.descSID), open: isUnlocked(g) });
      }
    }
    const seen = new Set();
    return out.filter((o) => (seen.has(o.key) ? false : seen.add(o.key))).sort((a, b) => (b.open - a.open) || a.name.localeCompare(b.name));
  }

  function optionTile(o, selected, onPick) {
    return el('button', {
      class: 'lo-option' + (o.open ? '' : ' locked') + (selected ? ' selected' : ''), disabled: !o.open,
      'data-tip': [o.name, o.desc, o.open ? null : '🔒 ' + (o.reason || 'Locked')].filter(Boolean).join('\n'),
      onclick: () => onPick(o.key),
    }, item(o.image, '90x54'), el('span', {}, o.name), o.open ? null : el('span', { class: 'lo-lock' }, '🔒'));
  }

  function slotRow(label, current, onOpen, extra) {
    return el('div', { class: 'lo-slot' },
      el('span', { class: 'lo-slot-label dim small-caps' }, label),
      el('button', { class: 'lo-current', onclick: onOpen }, current ? item(current.image, '147x88') : null,
        el('span', { class: 'tw-name' }, current ? current.name : '—'), el('span', { class: 'dim' }, 'Change ▾')),
      extra || null);
  }

  async function useLoadout() {
    const d = st.lo;
    if (!d || d.saving) return;
    d.saving = true;
    render();
    // Battlelog'un loadoutSerialize() çıktısıyla aynı biçim
    const payload = { items: { kits: d.kits }, accessories: d.accessories, vehicles: d.vehicles };
    try {
      await invoke('use_loadout', { loadout: payload });
      setStatus('Loadout applied; it takes effect on your next spawn.', 'ok');
      st.lo = null;
      await load('loadout', true);
    } catch (err) {
      d.saving = false;
      setStatus('Couldn’t apply loadout: ' + err, 'error');
      render();
    }
  }

  function renderLoadout() {
    const lo = st.data.loadout;
    const d = loadoutDraft();
    const kit = d.kit;
    const sel = d.kits[kit] || {};
    const find = (key) => {
      const w = (lo.weapons || []).find((x) => x.guid === key);
      if (w) return { name: tr(w.nameSID, w.name), image: w.image, weapon: w };
      for (const list of Object.values(lo.kititems || {})) { const g = list.find((x) => x.guid === key); if (g) return { name: tr(g.nameSID, g.slug), image: g.image }; }
      const s = (lo.specs || []).find((x) => x.guid === key);
      if (s) return { name: tr(s.nameSID, s.slug), image: s.image };
      return key ? { name: '—', image: null } : null;
    };
    const setSlot = (slot, key) => { d.kits[kit] = { ...d.kits[kit], [slot]: key }; d.dirty = true; d.picker = null; render(); };
    const setAcc = (guid, s, id) => { d.accessories[guid] = { ...(d.accessories[guid] || {}), [s]: id }; d.dirty = true; d.picker = null; render(); };

    const accessoryRows = (weaponGuid) => {
      const w = (lo.weapons || []).find((x) => x.guid === weaponGuid);
      if (!w || !(w.accessories || []).length) return null;
      const bySlot = {};
      for (const a of w.accessories) (bySlot[a.slot] = bySlot[a.slot] || []).push(a);
      const cur = d.accessories[weaponGuid] || {};
      return el('div', { class: 'lo-accs' }, Object.keys(bySlot).sort().map((s) => {
        // Seçim yoksa oyundaki varsayılan: "yok" seçeneği ya da varsayılan kamuflaj
        const chosen = bySlot[s].find((a) => a.id === cur[s])
          || bySlot[s].find((a) => /^ID_P_ANAME_NO/.test(a.id) || a.id === 'ID_P_ANAME_DEFAULTCAMO') || bySlot[s][0];
        const pickerId = `acc:${weaponGuid}:${s}`;
        return el('div', { class: 'lo-acc' },
          el('button', { class: 'lo-acc-btn', 'data-tip': ACC_SLOTS[s] || 'Eklenti', onclick: () => { d.picker = d.picker === pickerId ? null : pickerId; render(); } },
            item(chosen.image, '79x43'), el('span', {}, tr(chosen.name, chosen.id.replace(/^ID_P_ANAME_/, '')))),
          d.picker === pickerId ? el('div', { class: 'lo-picker' }, bySlot[s].map((a) => optionTile(
            {
              key: a.id, name: tr(a.name, a.id.replace(/^ID_P_ANAME_/, '')), image: a.image, desc: tr(a.desc), open: accessoryUnlocked(a, weaponGuid),
              reason: requirementsState(a.req, (((st.data.weapons || {}).weapons || []).find((x) => x.guid === weaponGuid) || {}).kills).text,
            },
            a.id === chosen.id, (id) => setAcc(weaponGuid, s, id)))) : null);
      }));
    };

    const slotBlock = (slot) => {
      const current = find(sel[slot]);
      const pickerId = 'slot:' + slot;
      return el('div', { class: 'lo-block' },
        slotRow(SLOT_LABELS[slot], current, () => { d.picker = d.picker === pickerId ? null : pickerId; render(); }),
        d.picker === pickerId ? el('div', { class: 'lo-picker' }, loadoutOptions(slot, kit).map((o) => optionTile(o, o.key === sel[slot], (key) => setSlot(slot, key)))) : null,
        (slot === 'primary' || slot === 'secondary') && sel[slot] ? accessoryRows(sel[slot]) : null);
    };

    const vehicleBlock = (cat) => {
      const slots = (lo.vehicleUnlocks || {})[cat] || {};
      const cur = d.vehicles[cat] || {};
      const keys = Object.keys(cur).length ? Object.keys(cur) : Object.keys(slots);
      return el('div', { class: 'lo-vehicle' },
        el('span', { class: 'kit-name' }, vehicleCat(cat)),
        el('div', { class: 'lo-accs' }, keys.map((s) => {
          const options = slots[s.split(' ').pop()] || slots[s] || [];
          // Battlelog stores the unlock id (0 = default), not an index
          const chosen = options.find((o) => o.id === cur[s]) || options[0];
          const pickerId = `veh:${cat}:${s}`;
          return el('div', { class: 'lo-acc' },
            el('button', { class: 'lo-acc-btn', 'data-tip': VEHICLE_SLOTS[s] || s, onclick: () => { d.picker = d.picker === pickerId ? null : pickerId; render(); } },
              chosen ? item(chosen.image, '79x43') : null, el('span', {}, chosen ? tr(chosen.name, chosen.id) : (VEHICLE_SLOTS[s] || s))),
            d.picker === pickerId ? el('div', { class: 'lo-picker' }, options.map((o) => optionTile(
              { key: o.id, name: tr(o.name, o.id), image: o.image, desc: tr(o.desc), open: +o.completion >= 100 },
              o === chosen, (id) => { d.vehicles[cat] = { ...cur, [s]: id }; d.dirty = true; d.picker = null; render(); }))) : null);
        })));
    };

    const kits = (lo.kits || [1, 2, 32, 8]).map(Number);
    return [
      el('div', { class: 'toolbar lo-toolbar' },
        el('div', { class: 'chips' }, kits.map((k) => {
          const [, label, file] = KITS.find(([id]) => id === k) || [k, 'Class ' + k, 'assault'];
          return el('button', { class: 'chip kit-chip', 'aria-pressed': String(kit === k), onclick: () => { d.kit = k; d.picker = null; render(); } }, kitIcon(file), label);
        })),
        el('div', { class: 'chips' },
          d.dirty ? el('button', { class: 'btn', onclick: () => { st.lo = null; render(); } }, 'Undo changes') : null,
          el('button', { class: 'btn btn-primary', disabled: !d.dirty || d.saving, onclick: useLoadout }, d.saving ? 'Applying…' : 'Use this loadout'))),
      el('section', { class: 'card lo-kit' },
        el('div', { class: 'lo-portrait' }, portrait((KITS.find(([id]) => id === kit) || [0, 0, 'assault'])[2], 'l')),
        el('div', { class: 'lo-slots' }, ['primary', 'secondary', 'gadget1', 'gadget2', 'specialization'].map(slotBlock))),
      el('section', { class: 'card' }, el('h2', {}, 'Vehicles'),
        el('div', { class: 'lo-vehicles' }, (lo.vehicleCategories || Object.keys(d.vehicles)).map(vehicleBlock))),
    ];
  }

  /* ---------- oyun etkinliği ---------- */

  function renderActivity() {
    const raw = st.data.activity;
    const list = Array.isArray(raw) ? raw : Object.values(raw || {}).find(Array.isArray) || [];
    if (!list.length) return el('p', { class: 'friends-empty' }, 'Battlelog returned no game activity for this soldier.');
    return el('section', { class: 'card' }, el('h2', {}, `Game activity (${list.length})`),
      el('ul', { class: 'activity' }, list.map((e) => {
        const when = e.creationDate || e.timestamp || e.createdAt;
        const text = plainText(e.text || e.message || e.title || e.event || '') || JSON.stringify(e).slice(0, 160);
        return el('li', {}, el('span', {}, text), when ? el('span', { class: 'dim' }, new Date(+when * 1000).toLocaleString('en-US')) : null);
      })));
  }

  /* ---------- whose soldier ---------- */

  const isOwn = () => !!(st.persona && st.own && st.persona.id === st.own.id);

  function switchTo(persona) {
    if (persona && st.persona && persona.id === st.persona.id) { render(); return; }
    st.persona = persona;
    st.data = { overview: null, weapons: null, vehicles: null, unlocks: null, assignments: null, awards: null, dogtags: null, loadout: null, activity: null };
    st.dtPick = null;
    st.lo = null;
    st.error = {};
    st.detail = null;
    render();
    if (!$('view-soldier').hidden) loadTab(st.tab);
  }

  /* ---------- player search ---------- */

  const search = { q: '', results: null, loading: false, error: '', open: false };

  async function runSearch() {
    const q = search.q.trim();
    if (q.length < 2) { search.error = 'Type at least 2 characters.'; search.results = null; search.open = true; render(); return; }
    search.loading = true;
    search.error = '';
    search.open = true;
    render();
    try {
      search.results = await invoke('search_players', { query: q });
    } catch (err) {
      search.error = String(err);
      search.results = null;
    } finally {
      search.loading = false;
    }
    render();
  }

  function avatarOf(p) {
    const box = el('span', { class: 'avatar' }, String(p.personaName || '?').slice(0, 1).toUpperCase());
    if (/^[0-9a-f]{32}$/.test(p.gravatarMd5 || '')) {
      const img = icon(`https://secure.gravatar.com/avatar/${p.gravatarMd5}?s=80&d=404`, 'avatar-img');
      if (img) box.append(img);
    }
    return box;
  }

  function searchResults() {
    if (!search.open || !(search.loading || search.error || search.results)) return null;
    let inner;
    if (search.loading) inner = el('p', { class: 'dim' }, 'Searching…');
    else if (search.error) inner = el('p', { class: 'detail-error' }, search.error);
    else if (!search.results.length) inner = el('p', { class: 'dim' }, 'No Battlefield 3 PC soldier found.');
    else {
      inner = search.results.map((p) => el('button', {
        class: 'search-result', type: 'button',
        onclick: () => { search.open = false; Soldier.open({ id: p.personaId, name: p.personaName }); },
      }, avatarOf(p), el('div', { class: 'two-line' },
        el('span', { class: 'tw-name' }, (p.clanTag ? `[${p.clanTag}] ` : '') + p.personaName),
        p.username && p.username !== p.personaName ? el('span', { class: 'dim' }, 'Battlelog user: ' + p.username) : null)));
    }
    return el('div', { class: 'search-results' }, inner);
  }

  function searchBar() {
    const viewing = st.persona && !isOwn()
      ? el('div', { class: 'viewing' },
        el('span', {}, 'Viewing ', el('strong', {}, st.persona.name || 'soldier')),
        st.own ? el('button', { class: 'btn btn-small', type: 'button', onclick: () => Soldier.openOwn() }, '← Back to my soldier') : null)
      : el('span', {});
    return el('div', { class: 'player-bar' }, viewing,
      el('form', { class: 'player-search', onsubmit: (e) => { e.preventDefault(); runSearch(); } },
        el('input', {
          id: 'player-search', type: 'search', placeholder: 'Find a soldier by name…', value: search.q, maxlength: '32',
          autocomplete: 'off', spellcheck: 'false',
          oninput: (e) => { search.q = e.target.value; },
          onkeydown: (e) => { if (e.key === 'Escape') { search.open = false; render(); } },
        }),
        el('button', { class: 'btn btn-small', type: 'submit' }, 'Search'),
        searchResults()));
  }

  /* ---------- çizim ---------- */

  const TABS = [['overview', 'Overview'], ['weapons', 'Weapons'], ['vehicles', 'Vehicles'], ['awards', 'Awards'],
    ['assignments', 'Assignments'], ['dogtags', 'Dog Tags'], ['loadout', 'Loadout'], ['unlocks', 'Unlocks'], ['activity', 'Game Activity']];
  const RENDER = {
    overview: renderOverview, weapons: renderWeapons, vehicles: renderVehicles, unlocks: renderUnlocks,
    assignments: renderAssignments, awards: renderAwards, dogtags: renderDogtags,
    loadout: renderLoadout, activity: renderActivity,
  };
  const MAIN = { overview: 'overview', weapons: 'weapons', vehicles: 'vehicles', unlocks: 'unlocks', assignments: 'assignments', awards: 'awards', dogtags: 'dogtags', loadout: 'loadout', activity: 'activity' };

  function content() {
    if (!st.persona) return el('p', { class: 'friends-empty' }, state.loggedIn ? 'No BF3 soldier found on this account.' : 'Waiting for the Battlelog session…');
    if (st.detail) {
      const src = st.detail.type === 'weapon' ? st.data.weapons : st.data.vehicles;
      if (src) {
        const found = st.detail.type === 'weapon'
          ? (src.weapons || []).find((w) => w.slug === st.detail.key)
          : (src.vehicles || []).find((v) => v.guid === st.detail.key);
        if (found) return st.detail.type === 'weapon' ? renderWeaponDetail(found) : renderVehicleDetail(found);
        st.detail = null;
      } else return el('p', { class: 'friends-empty' }, 'Loading…');
    }
    const kind = MAIN[st.tab];
    if (st.data[kind]) return RENDER[st.tab]();
    if (st.error[kind]) return el('p', { class: 'friends-empty detail-error' }, st.error[kind]);
    return el('p', { class: 'friends-empty' }, 'Loading stats…');
  }

  function render() {
    const body = $('soldier-body');
    if (!body || $('view-soldier').hidden) return;
    const listTab = !st.detail && (st.tab === 'weapons' || st.tab === 'vehicles');
    $('search').placeholder = st.tab === 'vehicles' ? 'Search vehicles…' : 'Search weapons…';
    $('search').style.visibility = listTab ? '' : 'hidden';   // aranacak liste yalnızca bu sekmelerde var
    // Other players: no Loadout / Game activity (those need their own session)
    if (!isOwn() && (st.tab === 'loadout' || st.tab === 'activity')) st.tab = 'overview';
    const tabs = isOwn() ? TABS : TABS.filter(([k]) => k !== 'loadout' && k !== 'activity');
    body.replaceChildren(
      searchBar(),
      el('nav', { class: 'tabs soldier-tabs', role: 'tablist' }, tabs.map(([k, label]) => el('button', {
        class: 'tab', role: 'tab', 'aria-selected': String(st.tab === k),
        onclick: () => { st.tab = k; st.detail = null; loadTab(k); render(); },
      }, label))),
      el('div', { class: 'soldier-content' }, content()));
  }

  return {
    /** Oturumdan gelen aktif asker ("<personaId>:<ad>"). */
    setPersona(raw) {
      const m = /^(\d{1,20}):(.*)$/.exec(String(raw || ''));
      const persona = m ? { id: m[1], name: m[2] } : null;
      const wasOwn = !st.persona || (st.own && st.persona.id === st.own.id);
      st.own = persona;
      if (wasOwn) switchTo(persona);
    },
    /** Opens another player's soldier (read-only). persona: { id, name } */
    open(persona) {
      if (!persona || !persona.id) return;
      st.tab = 'overview';
      switchTo({ id: String(persona.id), name: persona.name || '' });
    },
    openOwn() { st.tab = 'overview'; switchTo(st.own); },
    show() {
      if (!Object.keys(st.strings).length) loadStrings();
      loadTab(st.tab);
      render();
    },
    refresh() { loadTab(st.tab, true); },
    render,
    /** Oturumdan gelen sahip olunan paketler ("512,1024,…"). */
    /** Aktif asker { id, name } (Co-op bölümü de kullanır). */
    persona() { return st.persona; },
    setExpansions(text) {
      st.expansions = new Set(String(text || '').split(',').filter(Boolean).map(Number));
      render();
    },
    placeholder() { return st.tab === 'vehicles' ? 'Search vehicles…' : 'Search weapons…'; },
  };
})();
