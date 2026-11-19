'use strict';

// Co-op ve Kampanya bölümü: kampanyayı başlatma, co-op hızlı eşleşme, görev başına
// eşleşme, bitirilen zorluklar ve arkadaş sıralaması.
const Coop = (() => {
  // Battlelog'un coop.coopmissions tablosu (adlar ve açıklamalar sitede İngilizce)
  const MISSIONS = [
    ['COOP_002', 'Hit and Run', 'Paris'],
    ['COOP_003', 'Drop ’em Like Liquid', 'Paris'],
    ['COOP_006', 'Fire from the Sky', 'Iran'],
    ['COOP_007', 'Operation Exodus', 'Iran'],
    ['COOP_009', 'Exfiltration', 'Baghdad'],
    ['COOP_010', 'The Eleventh Hour', 'Paris'],
  ];
  const DIFFS = [['EASY', 'Easy'], ['NORMAL', 'Normal'], ['HARD', 'Hard']];

  const st = { data: null, loading: false, error: '', diff: {}, quickDiff: 'NORMAL', busy: false };

  const card = (id) => (Assets.prefix ? `${Assets.prefix}/public/coop/cards/652x310/${id.toLowerCase()}.jpg` : '');

  async function load(force) {
    if (st.loading || (st.data && !force) || !state.loggedIn) return;
    const persona = Soldier.persona && Soldier.persona();
    if (!persona) return;
    st.loading = true;
    render();
    try {
      st.data = await invoke('coop_missions', { personaId: persona.id });
      st.error = '';
    } catch (err) {
      st.error = String(err);
    } finally {
      st.loading = false;
    }
    render();
  }

  async function start(level, difficulty) {
    if (st.busy) return;
    st.busy = true;
    render();
    const label = level === 'any' ? 'Co-op quick match' : (MISSIONS.find(([id]) => id === level) || [])[1];
    state.joining = label || '';
    setStatus(`Starting ${label}…`);
    try {
      state.joinServer = null;   // not a server join: keeps the join watchdog out
      await invoke('start_coop', { level, difficulty });
    } catch (err) {
      setStatus(String(err), 'error');
    } finally {
      setTimeout(() => { st.busy = false; render(); }, 3000);
    }
  }

  async function campaign() {
    if (st.busy) return;
    st.busy = true;
    render();
    state.joining = 'Campaign';
    setStatus('Starting campaign…');
    try {
      state.joinServer = null;
      await invoke('start_campaign');
    } catch (err) {
      setStatus(String(err), 'error');
    } finally {
      setTimeout(() => { st.busy = false; render(); }, 3000);
    }
  }

  function diffPicker(value, onPick) {
    return el('div', { class: 'diff-picker', role: 'radiogroup', 'aria-label': 'Difficulty' },
      DIFFS.map(([k, label]) => el('button', {
        class: 'chip', role: 'radio', 'aria-checked': String(value === k), 'aria-pressed': String(value === k),
        onclick: () => onPick(k),
      }, label)));
  }

  function isUnlocked(id) {
    const u = st.data && st.data.unlocked;
    // Battlelog biçimi: "COOP_006:HARD,EASY,NORMAL;COOP_007:HARD,EASY,NORMAL"
    if (typeof u === 'string') return u.split(';').some((part) => part.split(':')[0] === id);
    if (Array.isArray(u)) return u.includes(id);
    if (u && typeof u === 'object') return !!u[id];
    return true;   // bilinmiyorsa açık say; Battlelog kilitliyse eşleşmeyi kendisi reddeder
  }

  function missionCard([id, title, place]) {
    const info = (st.data && st.data.missions && st.data.missions[id]) || {};
    const done = info.completed || {};
    const open = isUnlocked(id);
    const diff = st.diff[id] || 'NORMAL';
    const board = info.leaderboard || [];
    return el('div', { class: 'coop-card' + (open ? '' : ' locked') },
      el('div', { class: 'coop-img' }, icon(card(id), 'coop-pic', title),
        el('div', { class: 'coop-title' }, el('span', { class: 'small-caps' }, place), el('strong', { lang: 'en' }, title)),
        open ? null : el('span', { class: 'coop-lock' }, '🔒 Finish the previous mission to unlock')),
      el('div', { class: 'coop-body' },
        el('div', { class: 'coop-done' }, DIFFS.map(([k, label]) =>
          el('span', { class: 'tag' + (done[k] ? ' tag-ok' : ''), 'data-tip': done[k] ? `Completed on ${label}` : `Not completed on ${label} yet` },
            (done[k] ? '✓ ' : '') + label))),
        board.length ? el('ol', { class: 'coop-board' }, board.slice(0, 3).map((b) =>
          el('li', {}, el('span', {}, (b.clanTag ? `[${b.clanTag}] ` : '') + (b.name || '—')), el('span', { class: 'num dim' }, Number(b.score || 0).toLocaleString('en-US'))))) : null,
        el('div', { class: 'coop-actions' },
          diffPicker(diff, (k) => { st.diff[id] = k; render(); }),
          el('button', { class: 'btn btn-primary btn-small', disabled: !open || st.busy, onclick: () => start(id, diff) }, 'Find match'))));
  }

  function render() {
    const body = $('coop-body');
    if (!body || $('view-coop').hidden) return;
    const parts = [
      el('div', { class: 'coop-hero' },
        el('section', { class: 'card hero-card campaign', style: Assets.prefix ? `background-image:url("${cached(Assets.map('MP_Subway', '992x164'))}")` : null },
          el('div', { class: 'hero-text' },
            el('span', { class: 'small-caps dim' }, 'Singleplayer'),
            el('h1', {}, 'Campaign'),
            el('p', { class: 'dim' }, 'Starts the story or continues where you left off. The game launches through the EA app.'),
            el('button', { class: 'btn btn-primary', disabled: st.busy, onclick: campaign }, 'Play campaign'))),
        el('section', { class: 'card hero-card quick', style: Assets.prefix ? `background-image:url("${cached(card('COOP_007'))}")` : null },
          el('div', { class: 'hero-text' },
            el('span', { class: 'small-caps dim' }, 'Co-op'),
            el('h1', {}, 'Quick match'),
            el('p', { class: 'dim' }, 'Matches you with a random player on one of your unlocked missions.'),
            el('div', { class: 'coop-actions' },
              diffPicker(st.quickDiff, (k) => { st.quickDiff = k; render(); }),
              el('button', { class: 'btn btn-primary', disabled: st.busy, onclick: () => start('any', st.quickDiff) }, 'Find match'))))),
    ];
    if (!state.loggedIn) parts.push(el('p', { class: 'friends-empty' }, 'Waiting for the Battlelog session…'));
    else if (st.error) parts.push(el('p', { class: 'detail-error' }, st.error));
    parts.push(el('div', { class: 'tree-head' }, el('h2', {}, 'Co-op missions'),
      st.loading ? el('span', { class: 'dim' }, 'Loading mission info…') : null));
    parts.push(el('div', { class: 'coop-grid' }, MISSIONS.map(missionCard)));
    body.replaceChildren(...parts);
  }

  return {
    show() { render(); load(false); },
    refresh() { load(true); },
    render,
  };
})();
