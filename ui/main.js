'use strict';

const REFRESH_MS = 30000;

const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);
const $ = (id) => document.getElementById(id);

const state = {
  servers: [],
  pings: {},          // ip -> ms | null (yanıt yok); anahtar yoksa henüz ölçülmedi
  detail: {},         // guid -> { server, players }
  real: {},           // guid -> { n: players actually connected, at: ms }
  selected: null,
  sort: { key: 'players', dir: -1 },
  query: '',          // isim araması (yerel)
  requestId: 0,       // eski yanıtları ayıklamak için
  loading: false,
  joining: '',        // en son katılma isteği gönderilen sunucunun adı
  tab: loadTab(),     // 'all' | 'favourites' | 'history'
  view: loadView(),   // 'servers' | 'friends'
  loggedIn: false,
  favGuids: new Set(),
  favPending: new Set(),
  joinServer: null,   // en son katılınmaya çalışılan sunucu (şifre yeniden sorulurken lazım)
};

const VIEWS = ['servers', 'friends', 'soldier', 'coop', 'private'];

const TABS = {
  all: { load: () => invoke('list_servers', { filters: Filters.payload() }) },
  favourites: {
    load: () => invoke('favourite_servers'),
    empty: 'No favourite servers yet. Select a server and press the ☆ button.',
  },
  history: {
    load: () => invoke('history_servers'),
    empty: 'You haven’t played on any server yet.',
  },
};

function loadView() {
  try { const v = localStorage.getItem('bl.view'); return VIEWS.includes(v) ? v : 'servers'; } catch (e) { return 'servers'; }
}

/** Üstteki bölüm menüsü. */
function setView(view) {
  state.view = VIEWS.includes(view) ? view : 'servers';
  try { localStorage.setItem('bl.view', state.view); } catch (e) {}
  document.querySelectorAll('.section').forEach((b) => b.setAttribute('aria-current', b.dataset.view === state.view ? 'page' : 'false'));
  $('view-servers').hidden = state.view !== 'servers';
  $('view-friends').hidden = state.view !== 'friends';
  $('view-soldier').hidden = state.view !== 'soldier';
  $('view-coop').hidden = state.view !== 'coop';
  $('view-private').hidden = state.view !== 'private';
  // Co-op and Private have no list to search
  $('search').style.visibility = state.view === 'coop' || state.view === 'private' ? 'hidden' : '';
  $('search').placeholder = { friends: 'Search friends…', soldier: Soldier.placeholder() }[state.view] || 'Search server name…';
  if (state.view === 'friends') { Friends.render(); if (state.loggedIn) Friends.load(false); }
  if (state.view === 'soldier') Soldier.show();
  if (state.view === 'coop') Coop.show();
  if (state.view === 'private') Private.show();
}

function loadTab() {
  try {
    const t = localStorage.getItem('bl.tab');
    return t === 'favourites' || t === 'history' ? t : 'all';
  } catch (e) { return 'all'; }
}

/* ---------- veri yardımcıları ---------- */

const regionNames = (() => { try { return new Intl.DisplayNames(['en'], { type: 'region' }); } catch (e) { return null; } })();
/** "de" -> "Germany" */
function countryName(cc) {
  if (!cc) return '';
  try { return (regionNames && regionNames.of(String(cc).toUpperCase())) || String(cc).toUpperCase(); } catch (e) { return String(cc).toUpperCase(); }
}

const mapName = (id) => MAPS[id] || id || '—';
const modeName = (id) => MODES[id] || 'Mode ' + id;
const players = (s) => (s.slots && s.slots['2']) || { current: 0, max: 0 };
const queued = (s) => (s.slots && s.slots['1'] && s.slots['1'].current) || 0;

/* Some servers report more players than are connected to climb the list. The roster on the
   server page is real, so the list shows that count once it's known (fetched in the background). */
const REAL_TTL = 60000;
const realCount = (s) => { const r = state.real[s.guid]; return r ? r.n : null; };
const shownCount = (s) => { const r = realCount(s); return r == null ? players(s).current : r; };
/** Reported count is clearly padded: well above the roster (a few players may still be loading). */
const isFake = (s) => { const r = realCount(s), c = players(s).current; return r != null && c - r >= 5 && c > r * 1.3; };

async function loadRealCounts() {
  const now = Date.now();
  const guids = state.servers
    .filter((s) => players(s).current > 0 && !(state.real[s.guid] && now - state.real[s.guid].at < REAL_TTL))
    .map((s) => s.guid);
  if (!guids.length) return;
  try {
    const counts = await invoke('real_player_counts', { guids });
    for (const [g, n] of Object.entries(counts)) state.real[g] = { n, at: Date.now() };
    render();
    if (state.selected) renderDetail();
  } catch (err) {
    console.error('real counts', err);
  }
}
const presetName = (s) => PRESETS[s.preset] || 'Custom';
const expansionName = (id) => (EXPANSIONS.find(([x]) => x === +id) || [0, 'Battlefield 3'])[1];

/** Sunucu açıklamaları HTML içerebilir; yalnızca düz metnini gösteririz. */
function plainText(html) {
  if (!html) return '';
  return new DOMParser().parseFromString(String(html), 'text/html').body.textContent.trim();
}

function el(tag, props, ...children) {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(props || {})) {
    if (k === 'class') node.className = v;
    else if (k === 'dataset') Object.assign(node.dataset, v);
    else if (k.startsWith('on')) node.addEventListener(k.slice(2), v);
    else if (v !== false && v != null) node.setAttribute(k, v === true ? '' : v);
  }
  for (const c of children.flat(Infinity)) {
    if (c != null && c !== false) node.append(c);
  }
  return node;
}

// src: mesajın kaynağı. Liste yenilemesi yalnızca kendi mesajını siler, katılma durumunu silmez.
function setStatus(text, kind, src) {
  const s = $('status');
  s.textContent = text || '';
  s.title = text || '';
  s.dataset.kind = kind || '';
  s.dataset.src = src || '';
}

/* ---------- yükleme ---------- */

async function refresh(manual) {
  if (state.tab !== 'all' && !state.loggedIn) return;   // girişten sonra onSession yükler
  const id = ++state.requestId;
  state.loading = true;
  if (manual || !state.servers.length) setStatus('Loading servers…', '', 'list');
  const tab = state.tab;
  try {
    const servers = await TABS[tab].load();
    if (id !== state.requestId) return;       // bu arada filtre ya da sekme değişti
    state.loading = false;
    state.servers = servers;
    if (tab === 'favourites') setFavourites(servers);
    if ($('status').dataset.src === 'list') setStatus('');
    render();
    measurePings(manual);
    loadRealCounts();
  } catch (err) {
    if (id !== state.requestId) return;
    if (manual || !state.servers.length) setStatus(String(err), 'error', 'list');
    if (!state.servers.length) render();
  } finally {
    if (id === state.requestId) state.loading = false;
  }
}

async function measurePings(all) {
  const ips = [...new Set(state.servers.map((s) => s.ip))].filter((ip) => ip && (all || !(ip in state.pings)));
  if (!ips.length) return;
  try {
    Object.assign(state.pings, await invoke('ping_servers', { ips }));
    render();
  } catch (err) {
    console.error('ping', err);
  }
}

async function loadDetail(guid) {
  try {
    state.detail[guid] = await invoke('server_detail', { guid });
    const roster = state.detail[guid].players;
    if (Array.isArray(roster)) { state.real[guid] = { n: roster.length, at: Date.now() }; render(); }
  } catch (err) {
    state.detail[guid] = { error: String(err) };
  }
  if (state.selected === guid) renderDetail();
}

/* ---------- sekmeler ve favoriler ---------- */

function setTab(tab) {
  if (!TABS[tab]) return;
  const changed = tab !== state.tab;
  state.tab = tab;
  try { localStorage.setItem('bl.tab', tab); } catch (e) {}
  document.querySelectorAll('.tab').forEach((b) => b.setAttribute('aria-selected', String(b.dataset.tab === tab)));
  document.querySelector('.filters').classList.toggle('inactive', tab !== 'all');
  if (!changed) return;
  state.servers = [];
  render();
  refresh(true);
}

function setFavourites(servers) {
  state.favGuids = new Set(servers.map((s) => s.guid));
  $('fav-count').textContent = state.favGuids.size ? String(state.favGuids.size) : '';
}

async function loadFavourites() {
  try {
    setFavourites(await invoke('favourite_servers'));
    render();
  } catch (err) {
    console.error('favoriler', err);
  }
}

async function toggleFavourite(guid) {
  if (state.favPending.has(guid)) return;
  const server = state.servers.find((s) => s.guid === guid);
  state.favPending.add(guid);
  renderDetail();
  try {
    const isFav = await invoke('toggle_favourite', { guid });
    if (isFav) state.favGuids.add(guid); else state.favGuids.delete(guid);
    $('fav-count').textContent = state.favGuids.size ? String(state.favGuids.size) : '';
    if (!isFav && state.tab === 'favourites') state.servers = state.servers.filter((s) => s.guid !== guid);
    setStatus((isFav ? 'Added to favourites' : 'Removed from favourites') + (server ? ': ' + server.name : ''), 'ok');
  } catch (err) {
    setStatus(String(err), 'error');
  } finally {
    state.favPending.delete(guid);
    render();
  }
}

/** Şifreli sunucu için şifre ister; vazgeçilirse null döner. */
function askPassword(name, error) {
  const dlg = $('pw-dialog');
  $('pw-server').textContent = name || '';
  $('pw-error').hidden = !error;
  $('pw-error').textContent = error || '';
  $('pw-input').value = '';
  return new Promise((resolve) => {
    const done = (value) => {
      $('pw-form').removeEventListener('submit', onSubmit);
      $('pw-cancel').removeEventListener('click', onCancel);
      dlg.removeEventListener('cancel', onCancel);
      if (dlg.open) dlg.close();
      resolve(value);
    };
    const onSubmit = (e) => { e.preventDefault(); done($('pw-input').value); };
    const onCancel = (e) => { e.preventDefault(); done(null); };
    $('pw-form').addEventListener('submit', onSubmit);
    $('pw-cancel').addEventListener('click', onCancel);
    dlg.addEventListener('cancel', onCancel);
    dlg.showModal();
    $('pw-input').focus();
  });
}

/** extra: { name, friend } — listede olmayan sunucu (ör. arkadaşın sunucusu) için. */
/** isRetry: otomatik düzeltmeden sonra aynı katılmanın tekrarı (deneme sayacı sıfırlanmaz,
 *  şifre yeniden sorulmaz). */
async function join(guid, passwordError, extra, isRetry) {
  const server = state.servers.find((s) => s.guid === guid)
    || (state.joinServer && state.joinServer.guid === guid ? state.joinServer : null)
    || (extra && extra.name ? { name: extra.name } : null);
  const friend = (extra && extra.friend) || null;
  if (!isRetry) { state.fixTries = 0; state.retryTries = 0; }
  watch.sawGame = false;   // a new launch: the watchdog waits for this game to appear
  watch.closed = false;
  const previous = state.joinServer && state.joinServer.guid === guid ? state.joinServer : null;
  state.joinServer = { guid, name: server ? server.name : '', hasPassword: !!(server && server.hasPassword), friend };
  state.joining = server ? server.name : '';

  let password = null;
  if (server && server.hasPassword) {
    // Şifre yalnızca bellekte, aynı katılmanın otomatik tekrarı için tutulur.
    password = isRetry && previous && previous.password ? previous.password : await askPassword(server.name, passwordError);
    if (password == null) { setStatus(''); return; }
    state.joinServer.password = password;
  }
  setStatus('Preparing to join…' + (server ? ' — ' + server.name : ''));
  try {
    let gameDir = null;
    try { gameDir = localStorage.getItem('bl.gameDir.v1') || null; } catch (e) { /* storage off */ }
    const note = await invoke('join_server', { guid, password, friendPersonaId: friend, gameDir });
    if (note && $('status').textContent.startsWith('Preparing to join')) setStatus(note + (server ? ' — ' + server.name : ''));
  } catch (err) {
    setStatus(String(err), 'error');
  }
}

/** Battlelog errors that mean a game process is still hanging around:
 *  "You are already running another Battlelog game", "You have already joined this server". */
const STUCK_GAME_ERROR = /already running another Battlelog game|already joined this server/i;

/** Automatic fix for the errors above:
 *  1st try: close the stuck game and clear the launch request, then join again.
 *  2nd try: also restart the EA app, then join again.
 *  fallback: server to rejoin when the join didn't start from the launcher (e.g. from the bottom bar). */
async function autoFixAnotherGame(fallback) {
  if (state.fixing) return;
  if (fallback && fallback.guid && (!state.joinServer || state.joinServer.guid !== fallback.guid)) {
    state.joinServer = { guid: fallback.guid, name: fallback.name || '', hasPassword: false, friend: null };
    state.fixTries = 0;
  }
  const target = state.joinServer;
  const attempt = (state.fixTries || 0) + 1;
  if (attempt > 2) {
    setStatus('The game still seems stuck and the automatic fix didn\'t help. Close the game and the EA app, then try again.', 'error');
    return;
  }
  if (!target) {
    // Nothing to rejoin: still close the stuck game so the next join works.
    state.fixTries = 2;
    invoke('fix_another_game', { restartEa: false }).catch(() => {});
    setStatus('Closed the stuck game; you can join again now.');
    return;
  }
  state.fixTries = attempt;
  state.fixing = true;
  setStatus(attempt === 1 ? 'Closing the stuck game…' : 'Restarting the EA app… (this can take a few seconds)');
  try {
    await invoke('fix_another_game', { restartEa: attempt === 2 });
    await new Promise((r) => setTimeout(r, attempt === 1 ? 2000 : 3000));
    state.fixing = false;
    setStatus('Fixed, joining again…' + (target.name ? ' — ' + target.name : ''));
    join(target.guid, null, target, true);
  } catch (err) {
    state.fixing = false;
    setStatus('Automatic fix failed: ' + err, 'error');
  }
}

/** "Game disconnected: could not join server": the game started but the server refused the
 *  connection (often a leftover player slot from a game that was closed, or an expired
 *  reservation after a long load). It usually works on the next try, so the launcher closes
 *  any leftover game, resets Battlelog's join state and joins again — at most twice. */
const JOIN_FAILED_ERROR = /could not join server/i;

async function autoRetryJoin(fallback) {
  if (state.fixing) return;
  if (fallback && fallback.guid && (!state.joinServer || state.joinServer.guid !== fallback.guid)) {
    state.joinServer = { guid: fallback.guid, name: fallback.name || '', hasPassword: false, friend: null };
    state.retryTries = 0;
  }
  const target = state.joinServer;
  const attempt = (state.retryTries || 0) + 1;
  if (!target || attempt > 2) {
    setStatus('Couldn\'t join the server after retrying; it may be full or not accepting players right now. Try another server.', 'error');
    return;
  }
  state.retryTries = attempt;
  state.fixing = true;
  setStatus(`Couldn’t join, trying again (${attempt}/2)…` + (target.name ? ' — ' + target.name : ''));
  try {
    // Also waits until the EA app's game launcher has fully exited (see fix_another_game).
    await invoke('fix_another_game', { restartEa: false });
    await new Promise((r) => setTimeout(r, 2000));
    state.fixing = false;
    join(target.guid, null, target, true);
  } catch (err) {
    state.fixing = false;
    setStatus('Automatic retry failed: ' + err, 'error');
  }
}

/** Join watchdog: Battlelog sometimes stays at "Initializing…" forever (e.g. the EA app
 *  dropped the launch request). If a server join shows no progress for STUCK_AFTER ms and no
 *  game process is starting, the join is reset and sent again (same 2-try limit as above). */
const STUCK_AFTER = 40000;
// sawGame: the game process (or the in-game state) was seen during this join attempt. If it
// is gone afterwards the player closed the game (Alt+F4) or it quit: reset the bar, never relaunch.
const watch = { spinning: false, key: '', since: 0, guid: '', sawGame: false, closed: false, checking: false };

function watchUgm(s) {
  const spinning = !!s && !s.hidden && !s.error && !s.warning && !(s.playing && s.playing.serverGuid)
    && !s.online && s.state !== 'launch_queue' && !s.coop && !s.campaign;
  const key = spinning ? (s.state || '') + '|' + (s.message || '') : '';
  if (key !== watch.key) { watch.key = key; watch.since = Date.now(); }
  watch.spinning = spinning;
  watch.guid = (spinning && s.server && s.server.guid) || '';
  if (s && ((s.playing && s.playing.serverGuid) || s.online)) watch.sawGame = true;
}

async function checkStuckJoin() {
  if (!watch.spinning || state.fixing || watch.checking || watch.closed) return;
  watch.checking = true;
  let starting = false;
  try { starting = await invoke('game_starting'); } catch (e) { /* treat as not starting */ }
  watch.checking = false;
  if (!watch.spinning || state.fixing) return;
  if (starting) { watch.sawGame = true; watch.since = Date.now(); return; }   // the game is (still) running
  if (watch.sawGame) {
    // The game was open and has closed while Battlelog still shows "Initializing…".
    watch.sawGame = false;
    watch.closed = true;   // no automatic relaunch until the player joins again
    try { await invoke('fix_another_game', { restartEa: false }); } catch (e) { /* bar stays; user can close it */ }
    setStatus('Game closed.');
    return;
  }
  if (Date.now() - watch.since < STUCK_AFTER) return;
  const target = state.joinServer;
  if (!target || (watch.guid && watch.guid !== target.guid)) return;
  if ((state.retryTries || 0) >= 2) {
    watch.since = Date.now();
    setStatus('Joining seems stuck. Close the bar at the bottom (✕) and try again.', 'error');
    return;
  }
  watch.since = Date.now();
  autoRetryJoin();
}
setInterval(checkStuckJoin, 5000);

function showQueue(position) {
  $('leave-queue').hidden = position == null;
}

/* ---------- Battlelog oturumu (gizli pencere) ---------- */

// Battlelog'un oyun durumları -> durum çubuğu metni. Listede olmayanlar Battlelog'un
// kendi metniyle gösterilir.
const JOIN_STATES = {
  REQUESTED: ['Getting server info…'],
  CHECKING_PASSWORD: ['Checking password…'],
  QUEUE_LEFT: ['Left the queue'],
  CAMPAIGN: ['Starting campaign…'],
  COOP_REQUESTED: ['Requesting co-op match…'],
  COOP_STARTED: ['Looking for a co-op match…'],
  COOP_FAILED: [null, 'error'],
  State_Matchmaking: ['Matchmaking…'],
  State_MatchmakeCoOp: ['Looking for a co-op match…'],
  State_ResumeCampaign: ['Opening campaign…'],
  State_WaitForPeerClient: ['Waiting for the other player…'],
  State_PeerClientConnected: ['Other player connected'],
  RESERVING_SLOT: ['Reserving slot…'],
  State_ClaimReservation: ['Launching game…'],
  State_ConnectToGameId: ['Launching game…'],
  State_Starting: ['Launching game…'],
  State_Init: ['Launching game…'],
  State_Connecting: ['Connecting to server…'],
  State_WaitForLevel: ['Waiting for level…'],
  State_GameLoading: ['Loading level…'],
  State_InQueue: ['Server is full, waiting in queue…'],
  State_Game: ['In game', 'ok'],
  State_GameLeaving: ['Leaving server…'],
  State_Error: [null, 'error'],
  LAUNCH_ERROR: [null, 'error'],
};

function setSession(kind, text) {
  $('session').dataset.kind = kind;
  $('session-text').textContent = text;
  const box = $('session-avatar');
  if (box && !box.querySelector('img')) box.textContent = kind === 'ok' && text ? text.slice(0, 1).toUpperCase() : '';
}

/** Profile picture of the signed-in user (Gravatar, like Battlelog); the ring shows the session state. */
function setAvatar(md5) {
  const box = $('session-avatar');
  if (!box) return;
  const initial = ($('session-text').textContent || '').slice(0, 1).toUpperCase();
  box.replaceChildren(initial);
  if (/^[0-9a-f]{32}$/.test(md5 || '')) {
    const img = icon(`https://secure.gravatar.com/avatar/${md5}?s=64&d=404`, 'session-avatar-img');
    if (img) { img.title = ''; box.append(img); }
  }
}

function onSession(p) {
  if (!p || !p.kind) return;
  switch (p.kind) {
    case 'logged_in': {
      setSession('ok', p.text || 'Signed in');
      Soldier.setPersona(p.state);
      if (state.view === 'soldier') Soldier.show();
      if (state.view === 'coop') Coop.show();
      const first = !state.loggedIn;
      state.loggedIn = true;
      if (first) {
        // Oturum gerektiren sekme açıksa artık yüklenebilir.
        if (state.tab === 'all') loadFavourites(); else refresh(true);
        Friends.load(false);
      }
      break;
    }
    case 'logging_in': setSession('wait', 'Signing in…'); break;
    case 'avatar': setAvatar(p.text); break;
    case 'expansions':
      window.blExpansions = new Set(String(p.text || '').split(',').filter(Boolean).map(Number));
      Soldier.setExpansions(p.text);
      break;
    case 'ugm': {
      let s = null;
      try { s = JSON.parse(p.text || 'null'); } catch (e) { s = null; }
      // Fixed automatically while tries are left; after that the bar shows Battlelog's error.
      if (s && (s.error || s.warning) && STUCK_GAME_ERROR.test(s.message || '') && (state.fixing || (state.fixTries || 0) < 2)) {
        autoFixAnotherGame(s.server && s.server.guid ? { guid: s.server.guid, name: s.server.name } : null);
        break;   // the bar shows our own status instead of the error
      }
      if (s && (s.error || s.warning) && JOIN_FAILED_ERROR.test(s.message || '') && (state.fixing || (state.retryTries || 0) < 2)) {
        autoRetryJoin(s.server && s.server.guid ? { guid: s.server.guid, name: s.server.name } : null);
        break;
      }
      if (s) { watchUgm(s); Ugm.update(s); }
      break;
    }
    case 'logged_out':
    case 'login_required': state.loggedIn = false; setSession('error', 'Sign-in required'); break;
    case 'ea': {
      const text = {
        starting: 'Starting the EA app…',
        restarting: 'Restarting the EA app…',
        login: 'The EA app is open but not signed in; sign in to the EA app.',
        missing: 'EA app not found; make sure it is installed.',
        timeout: 'The EA app didn’t start in time; open it manually and try again.',
      }[p.state];
      if (text) setStatus(text, p.state === 'starting' || p.state === 'restarting' ? '' : 'error', 'ea');
      else if ($('status').dataset.src === 'ea') setStatus('');   // hazır: kendi mesajımızı sil
      break;
    }
    case 'attention': setStatus('Battlelog needs your input: ' + (p.text || ''), 'error'); break;
    case 'notice': setStatus('Battlelog: ' + (p.text || '')); break;
    case 'join': {
      // Battlelog aynı hatayı genel hata olarak da gönderir; o da düzeltmeye gider.
      if (p.state === 'ANOTHER_GAME' || STUCK_GAME_ERROR.test(p.text || '')) {
        autoFixAnotherGame();
        break;
      }
      if (JOIN_FAILED_ERROR.test(p.text || '')) {
        if (state.fixing || (state.retryTries || 0) < 2) autoRetryJoin();
        else setStatus('Join error: ' + p.text, 'error');
        break;
      }
      if (p.state === 'WRONG_PASSWORD') {
        setStatus('Wrong password.', 'error');
        if (state.joinServer && !$('pw-dialog').open) join(state.joinServer.guid, 'Wrong password, try again.', state.joinServer);
        break;
      }
      if (p.state === 'QUEUE') {
        showQueue(p.text);
        setStatus(`Server is full, you are #${p.text} in queue` + (state.joining ? ' — ' + state.joining : ''));
        break;
      }
      showQueue(null);
      const known = JOIN_STATES[p.state];
      const isError = (known && known[1] === 'error') || /error/i.test(p.state || '');
      const text = (known && known[0]) || p.text || p.state;
      if (!text || /^(idle|initialized)$/i.test(text)) break;
      setStatus((isError ? 'Join error: ' : '') + text + (state.joining && !isError ? ' — ' + state.joining : ''),
        isError ? 'error' : (known && known[1]) || '');
      break;
    }
  }
}

/* ---------- filtre / sıralama ---------- */

function visibleServers() {
  const q = state.query.trim().toLowerCase();
  const list = q ? state.servers.filter((s) => String(s.name).toLowerCase().includes(q)) : [...state.servers];

  const { key, dir } = state.sort;
  const val = {
    name: (s) => String(s.name).toLowerCase(),
    mode: (s) => modeName(s.mapMode),
    map: (s) => mapName(s.map),
    players: (s) => shownCount(s),
    ping: (s) => state.pings[s.ip],
    country: (s) => countryName(s.country),
  }[key];
  return list.sort((a, b) => {
    const x = val(a), y = val(b);
    if (x == null && y == null) return 0;
    if (x == null) return 1;           // ölçülemeyenler her zaman sonda
    if (y == null) return -1;
    return (x < y ? -1 : x > y ? 1 : 0) * dir || String(a.name).localeCompare(String(b.name));
  });
}

/* ---------- çizim ---------- */

function pingCell(s) {
  if (!s.ip) return el('td', { class: 'num ping ping-none', title: 'Password-protected servers hide their address' }, '—');
  if (!(s.ip in state.pings)) return el('td', { class: 'num ping ping-wait' }, '…');
  const ms = state.pings[s.ip];
  if (ms == null) return el('td', { class: 'num ping ping-none', title: 'The server doesn’t answer pings' }, '—');
  const level = ms < 80 ? 'good' : ms < 150 ? 'mid' : 'bad';
  return el('td', { class: 'num ping ping-' + level }, ms + ' ms');
}

/** Battlelog's server icons: ranked chevron, PunkBuster, preset skull (lit for Hardcore). */
const SVG_NS = 'http://www.w3.org/2000/svg';
function svgIcon(path, viewBox) {
  const svg = document.createElementNS(SVG_NS, 'svg');
  svg.setAttribute('viewBox', viewBox || '0 0 16 16');
  svg.setAttribute('aria-hidden', 'true');
  const p = document.createElementNS(SVG_NS, 'path');
  p.setAttribute('d', path);
  p.setAttribute('fill', 'currentColor');
  svg.append(p);
  return svg;
}
const ICON_RANKED = 'M8 1.5 14.5 7v2.6L8 4.1 1.5 9.6V7zM8 7.4l6.5 5.5v2.6L8 10 1.5 15.5v-2.6z';
const ICON_SKULL = 'M8 1C4.4 1 2 3.4 2 6.6c0 1.9.9 3.3 2.2 4.1V13c0 .6.4 1 1 1h.8v-1.5h1.2V14h1.6v-1.5H10V14h.8c.6 0 1-.4 1-1v-2.3c1.3-.8 2.2-2.2 2.2-4.1C14 3.4 11.6 1 8 1zM5.6 9.4a1.5 1.5 0 1 1 0-3 1.5 1.5 0 0 1 0 3zm4.8 0a1.5 1.5 0 1 1 0-3 1.5 1.5 0 0 1 0 3zM8 9.6l.9 1.4H7.1z';

function serverIcons(s) {
  const ranked = !!+s.ranked, pb = !!+s.punkbuster, hc = +s.preset === 2;
  const item = (on, child, tip) => el('span', { class: 'sicon' + (on ? ' on' : ''), 'data-tip': tip }, child);
  return el('td', { class: 'col-icons' }, el('div', { class: 'cell-icons' },
    item(ranked, svgIcon(ICON_RANKED), ranked ? 'Ranked' : 'Unranked'),
    item(pb, el('span', { class: 'pb' }, 'PB'), pb ? 'PunkBuster' : 'No PunkBuster'),
    item(hc, svgIcon(ICON_SKULL), 'Preset: ' + presetName(s))));
}

function render() {
  const list = visibleServers();
  const focusedRow = document.activeElement && document.activeElement.closest('#rows tr');
  const focusedGuid = focusedRow && focusedRow.dataset.guid;
  $('rows').replaceChildren(...list.map((s) => {
    const p = players(s);
    const q = queued(s);
    const n = shownCount(s);
    const fake = isFake(s);
    const full = p.max > 0 && n >= p.max;
    return el('tr', {
      dataset: { guid: s.guid },
      class: s.guid === state.selected ? 'selected' : '',
      tabindex: '0',
    },
      el('td', { class: 'col-name' }, el('div', { class: 'cell-name' },
        el('span', { class: 'name', title: s.name }, s.name),
        el('span', { class: 'tags' },
          state.favGuids.has(s.guid) ? el('span', { class: 'fav-star', title: 'Favourite' }, '★') : null,
          s.hasPassword ? el('span', { class: 'tag tag-warn' }, 'Password') : null,
          s.preset !== 1 && s.preset !== 2 ? el('span', { class: 'tag' }, presetName(s)) : null,
          icon(Assets.expansionTag(s.gameExpansion), 'exp-tag', expansionName(s.gameExpansion)),
          null))),
      el('td', {}, el('div', { class: 'cell-map' },
        icon(Assets.map(s.map, '62x42'), 'map-thumb'),
        el('div', { class: 'two-line' },
          el('span', { class: 'ellip' }, mapName(s.map)),
          el('span', { class: 'ellip dim' }, modeName(s.mapMode))))),
      el('td', {}, s.country ? el('div', { class: 'cell-country', 'data-tip': countryName(s.country) },
        icon(Assets.flag(s.country), 'flag'), el('span', { class: 'cc' }, String(s.country).toUpperCase())) : el('span', { class: 'dim' }, '—')),
      serverIcons(s),
      el('td', { class: 'num players' + (full ? ' full' : '') },
        fake ? el('span', { class: 'fake', 'data-tip': `Fake player count\nThe server claims ${p.current} players, but only ${n} are connected.` }, '!') : null,
        el('span', { class: 'bar' }, el('span', { style: `width:${p.max ? Math.min(100, (n / p.max) * 100) : 0}%` })),
        `${n} / ${p.max}`, q ? el('span', { class: 'queue', title: 'Waiting in queue' }, ` +${q}`) : null),
      pingCell(s));
  }));

  if (focusedGuid) {
    const again = document.querySelector(`#rows tr[data-guid="${focusedGuid}"]`);
    if (again) again.focus();
  }

  document.querySelectorAll('[data-sort]').forEach((h) => {
    h.dataset.dir = h.dataset.sort === state.sort.key ? (state.sort.dir > 0 ? 'asc' : 'desc') : '';
  });

  const empty = $('empty');
  empty.hidden = list.length > 0;
  if (!list.length) {
    const failed = $('status').dataset.kind === 'error' && $('status').dataset.src === 'list';
    empty.textContent = state.servers.length ? 'No server matches this name.'
      : state.tab !== 'all' && !state.loggedIn ? 'Waiting for the Battlelog session…'
      : state.loading ? 'Loading servers…'
      : failed ? $('status').textContent
      : TABS[state.tab].empty || 'No server matches these filters.';
  }

  const total = state.servers.reduce((n, s) => n + shownCount(s), 0);
  $('summary').textContent = state.servers.length
    ? `Showing ${list.length} of ${state.servers.length} servers · ${total} players online`
    : '';

  if (state.selected && !state.servers.some((s) => s.guid === state.selected)) state.selected = null;
  renderDetail();
}

function renderDetail() {
  const box = $('detail');
  const s = state.servers.find((x) => x.guid === state.selected);
  if (!s) {
    box.replaceChildren(el('div', { class: 'detail-placeholder' },
      'Select a server to see its details.', el('br'), 'Double-click a server to join it.'));
    return;
  }
  const p = players(s);
  const d = state.detail[s.guid];
  const raw = (d && d.server && d.server.extendedInfo) || {};
  const info = { message: plainText(raw.message), desc: plainText(raw.desc) };
  const rotation = (d && d.server && d.server.maps && d.server.maps.maps) || [];
  const roster = (d && Array.isArray(d.players) && d.players) || [];
  const ms = state.pings[s.ip];

  box.replaceChildren(...[
    icon(Assets.map(s.map, '992x164'), 'detail-banner', mapName(s.map)),
    el('h1', {}, s.name),
    el('p', { class: 'detail-sub' }, `${modeName(s.mapMode)} · ${mapName(s.map)}`),
    el('div', { class: 'detail-actions' },
      el('button', { class: 'btn btn-primary btn-join', onclick: () => join(s.guid) }, 'Join server'),
      state.loggedIn ? el('button', {
        class: 'btn btn-fav' + (state.favGuids.has(s.guid) ? ' on' : ''),
        disabled: state.favPending.has(s.guid),
        title: state.favGuids.has(s.guid) ? 'Remove from favourites' : 'Add to favourites',
        'aria-pressed': String(state.favGuids.has(s.guid)),
        onclick: () => toggleFavourite(s.guid),
      }, state.favGuids.has(s.guid) ? '★' : '☆') : null),
    el('p', { class: 'hint' }, 'The game launches through the EA app; progress shows in the bar at the bottom.'),
    el('dl', { class: 'facts' },
      el('dt', {}, 'Players'), el('dd', {}, `${shownCount(s)} / ${p.max}` + (queued(s) ? ` (+${queued(s)} in queue)` : ''),
        isFake(s) ? el('span', { class: 'fake-note' }, ` · server claims ${p.current}`) : null),
      el('dt', {}, 'Ping'), el('dd', {}, ms != null ? ms + ' ms' : (!s.ip ? '—' : s.ip in state.pings ? 'No reply' : 'Measuring…')),
      el('dt', {}, 'Address'), el('dd', { class: 'mono' }, s.ip ? `${s.ip}:${s.port}` : 'Hidden'),
      el('dt', {}, 'Preset'), el('dd', {}, presetName(s)),
      el('dt', {}, 'Expansion'), el('dd', {}, expansionName(s.gameExpansion)),
      el('dt', {}, 'Country'), el('dd', {}, s.country ? el('span', { class: 'cell-country' }, icon(Assets.flag(s.country), 'flag'), countryName(s.country)) : '—'),
      el('dt', {}, 'Features'), el('dd', {}, [
        s.ranked ? 'Ranked' : 'Unranked',
        s.punkbuster ? 'PunkBuster' : null,
        s.hasPassword ? 'Password' : null,
      ].filter(Boolean).join(' · '))),
    info.message ? el('p', { class: 'detail-msg' }, info.message) : null,
    info.desc ? el('p', { class: 'detail-desc' }, info.desc) : null,
    d && d.error ? el('p', { class: 'detail-error' }, 'Couldn’t load details: ' + d.error) : null,
    !d ? el('p', { class: 'hint' }, 'Loading details…') : null,
    rotation.length ? el('section', {},
      el('h2', {}, `Map rotation (${rotation.length})`),
      el('ol', { class: 'rotation' }, rotation.map((r) =>
        el('li', { class: r.map === s.map && String(r.mapMode) === String(s.mapMode) ? 'current' : '' },
          el('span', { class: 'rot-map' }, icon(Assets.map(r.map, '30x21'), 'map-mini'), mapName(r.map)),
          el('span', { class: 'dim' }, modeName(r.mapMode)))))) : null,
    roster.length ? el('section', {},
      el('h2', {}, `Players (${roster.length})`),
      el('ul', { class: 'roster' }, roster.map((pl) => {
        const persona = pl.persona || {};
        const tag = persona.clanTag ? `[${persona.clanTag}] ` : '';
        const name = persona.personaName || (persona.user && persona.user.username) || '—';
        const id = pl.personaId || persona.personaId;
        return el('li', {}, id ? el('button', {
          class: 'roster-link', 'data-tip': 'Open soldier',
          onclick: () => { Soldier.open({ id, name: persona.personaName || name }); setView('soldier'); },
        }, tag + name) : tag + name);
      }))) : null,
  ].filter(Boolean));
}

/** Alt çubuktaki sunucu adına tıklanınca: Sunucular bölümünde o sunucuyu gösterir. */
function showServer(guid, name) {
  setView('servers');
  if (state.tab !== 'all') setTab('all');
  const found = state.servers.find((s) => s.guid === guid);
  if (!found && name) {
    state.query = name;
    $('search').value = name;
    render();
  }
  if (found) select(guid);
}

function select(guid) {
  if (state.selected === guid) return;
  state.selected = guid;
  document.querySelectorAll('#rows tr').forEach((tr) => tr.classList.toggle('selected', tr.dataset.guid === guid));
  renderDetail();
  loadDetail(guid);
}

/* ---------- olaylar ---------- */

function bind() {
  $('search').addEventListener('input', (e) => { state.query = e.target.value; if (state.view === 'friends') Friends.render(); else if (state.view === 'soldier') Soldier.render(); else render(); });
  document.querySelectorAll('.section').forEach((b) => b.addEventListener('click', () => {
    if (b.dataset.view === state.view) return;
    state.query = '';
    $('search').value = '';
    setView(b.dataset.view);
    render();
  }));
  $('reset').addEventListener('click', () => {
    state.query = '';
    $('search').value = '';
    Filters.reset();
  });

  $('refresh').addEventListener('click', () => {
    if (state.view === 'friends') Friends.load(true);
    else if (state.view === 'soldier') Soldier.refresh();
    else if (state.view === 'coop') Coop.refresh();
    else if (state.view === 'private') Private.refresh();
    else refresh(true);
  });
  $('leave-queue').addEventListener('click', () => {
    invoke('leave_queue').catch((err) => setStatus(String(err), 'error'));
  });
  document.querySelectorAll('.tab').forEach((b) => b.addEventListener('click', () => setTab(b.dataset.tab)));
  Settings.init();
  Settings.init();
  $('session').addEventListener('click', () => invoke('open_battlelog').catch((err) => setStatus(String(err), 'error')));

  document.querySelectorAll('[data-sort]').forEach((h) => h.addEventListener('click', () => {
    const key = h.dataset.sort;
    if (state.sort.key === key) state.sort.dir *= -1;
    else state.sort = { key, dir: key === 'players' ? -1 : 1 };
    render();
  }));

  const rows = $('rows');
  const guidOf = (e) => { const tr = e.target.closest('tr'); return tr && tr.dataset.guid; };
  rows.addEventListener('click', (e) => { const g = guidOf(e); if (g) select(g); });
  rows.addEventListener('dblclick', (e) => { const g = guidOf(e); if (g) join(g); });
  rows.addEventListener('keydown', (e) => {
    const g = guidOf(e);
    if (!g) return;
    if (e.key === 'Enter') { e.preventDefault(); if (state.selected === g) join(g); else select(g); }
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const tr = e.target.closest('tr');
      const next = e.key === 'ArrowDown' ? tr.nextElementSibling : tr.previousElementSibling;
      if (next) { next.focus(); select(next.dataset.guid); }
    }
  });

  setInterval(() => {
    if (document.hidden) return;
    if (state.view === 'servers') refresh(false);
    if (state.loggedIn) Friends.load(false);   // menüdeki çevrimiçi sayısı için her zaman
  }, REFRESH_MS);
}

bind();
Friends.init((online, requests) => {
  $('friends-online').textContent = online ? String(online) : '';
  $('friends-requests').hidden = !requests;
  $('friends-requests').textContent = requests ? String(requests) : '';
});
setView(state.view);
Filters.init(() => { if (state.tab === 'all') refresh(true); });
setTab(state.tab);
// Favori ve geçmiş sekmeleri oturum gerektirir; giriş tamamlanınca onSession yükler.
if (state.tab === 'all') refresh(true);
invoke('static_prefix').then((prefix) => {
  Assets.prefix = prefix;
  Filters.redraw();
  render();
}).catch(() => {});
invoke('server_regions').then((map) => Filters.setRegions(map)).catch(() => Filters.setRegions({}));

if (window.__TAURI__) {
  window.__TAURI__.event.listen('session', (e) => onSession(e.payload));
  Private.init();
  invoke('session_state').then((list) => list.forEach(onSession)).catch(() => {});
}

/* ---------- ipucu kutusu ----------
   data-tip özniteliği olan her öğenin üzerine gelince hemen açıklama gösterir
   (tarayıcının title ipucu gecikmeli ve küçük). İlk satır başlık olarak kalın yazılır. */
(() => {
  const tip = document.createElement('div');
  tip.className = 'tip';
  tip.hidden = true;
  document.body.append(tip);
  let current = null;
  const place = (e) => {
    const pad = 14, w = tip.offsetWidth, h = tip.offsetHeight;
    let x = e.clientX + pad, y = e.clientY + pad;
    if (x + w > innerWidth - 8) x = e.clientX - w - pad;
    if (y + h > innerHeight - 8) y = e.clientY - h - pad;
    tip.style.left = Math.max(8, x) + 'px';
    tip.style.top = Math.max(8, y) + 'px';
  };
  document.addEventListener('mouseover', (e) => {
    const t = e.target.closest && e.target.closest('[data-tip]');
    if (t === current) return;
    current = t;
    const text = t && t.getAttribute('data-tip');
    if (!text) { tip.hidden = true; return; }
    const [head, ...rest] = text.split('\n');
    tip.replaceChildren(el('strong', {}, head), ...rest.map((l) => el('span', {}, l)));
    tip.hidden = false;
    place(e);
  });
  document.addEventListener('mousemove', (e) => { if (!tip.hidden) place(e); });
  document.addEventListener('scroll', () => { tip.hidden = true; current = null; }, true);
})();
