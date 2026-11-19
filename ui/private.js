'use strict';

// Private servers: host a Venice Unleashed server for Steam friends, or join a friend's,
// through the Steam tunnel (bl-tunnel). No port forwarding on either side.
const Private = (() => {
  // VU game mode ids (MapList.txt) for the modes the launcher offers.
  const VU_MODES = [
    ['ConquestLarge0', 'Conquest Large'], ['ConquestSmall0', 'Conquest'], ['ConquestAssaultLarge0', 'Conquest Assault Large'],
    ['ConquestAssaultSmall0', 'Conquest Assault'], ['RushLarge0', 'Rush'], ['SquadRush0', 'Squad Rush'],
    ['SquadDeathMatch0', 'Squad Deathmatch'], ['TeamDeathMatch0', 'Team Deathmatch'], ['TeamDeathMatchC0', 'TDM Close Quarters'],
    ['GunMaster0', 'Gun Master'], ['Domination0', 'Domination'], ['TankSuperiority0', 'Tank Superiority'],
    ['Scavenger0', 'Scavenger'], ['CaptureTheFlag0', 'Capture the Flag'], ['AirSuperiority0', 'Air Superiority'],
  ];
  const STORE = 'bl.private.v1';

  const st = {
    status: null, error: '', busy: '',
    form: loadForm(),
    phase: 'idle',          // idle | starting | waiting-guid | hosting
    guid: '', peers: new Map(), log: [], showLog: false, tlog: [],
    friends: null, friendsError: '', friendsLoading: false,
    publicList: null, publicError: '', publicLoading: false, players: 0,
    bots: null, botsProgress: null,   // fun-bots install status / download progress
    joining: null,          // { name, phase: 'tunnel' | 'connected' }
    manual: { steamId: '', guid: '', password: '' },
  };

  function loadForm() {
    const d = { name: 'My BF3 server', password: '', maxPlayers: 16, public: false, maps: [['MP_Subway', 'ConquestLarge0'], ['MP_001', 'ConquestLarge0'], ['MP_011', 'TeamDeathMatch0']] };
    try { return Object.assign(d, JSON.parse(localStorage.getItem(STORE) || '{}')); } catch (e) { return d; }
  }
  const saveForm = () => { try { localStorage.setItem(STORE, JSON.stringify(st.form)); } catch (e) { /* ignore */ } };

  async function refreshStatus() {
    try { st.status = await invoke('vu_status'); } catch (err) { st.error = String(err); }
    try { st.bots = await invoke('vu_bots_status'); } catch (err) { /* shown as not installed */ }
    if (st.status) {
      if (!st.status.serverRunning && st.phase !== 'idle') { st.phase = 'idle'; st.peers.clear(); }
      if (st.status.serverRunning && st.status.hosting) st.phase = 'hosting';
      if (!st.status.joining) st.joining = null;
    }
    render();
  }

  async function loadPublic() {
    if (st.publicLoading) return;
    st.publicLoading = true;
    render();
    try { st.publicList = await invoke('vu_public_servers'); st.publicError = ''; } catch (err) { st.publicError = String(err); }
    st.publicLoading = false;
    render();
  }

  async function loadFriends() {
    if (st.friendsLoading) return;
    st.friendsLoading = true;
    render();
    try { st.friends = await invoke('vu_friends'); st.friendsError = ''; } catch (err) { st.friendsError = String(err); }
    st.friendsLoading = false;
    render();
  }

  async function act(name, fn) {
    if (st.busy) return;
    st.busy = name;
    st.error = '';
    render();
    try { await fn(); } catch (err) { st.error = String(err); }
    st.busy = '';
    await refreshStatus();
  }

  /** One readable line per tunnel event (also used to diagnose failed connections). */
  function tunnelLine(p) {
    const t = new Date().toLocaleTimeString('en-US', { hour12: false });
    if (p.event === 'stats') {
      const ports = (p.ports || []).map((x) => `${x.port}: VU→tunnel ${x.fromLocal}, →Steam ${x.toSteam}${x.sendErrors ? ' (send errors ' + x.sendErrors + ')' : ''}, Steam→ ${x.fromSteam}, →VU ${x.toLocal}${x.dropped ? ' (dropped ' + x.dropped + ')' : ''}`);
      return `[${t}] [${p.source}] packets  ${ports.join('  |  ')}${p.extra && p.extra.peers != null ? '  |  peers ' + p.extra.peers : ''}`;
    }
    const detail = p.event === 'local' ? `VU client uses ${p.from} for port ${p.port}`
      : p.event === 'peer' ? `${p.name || p.steamId} connected through Steam`
      : p.event === 'peer_left' ? `${p.steamId} left`
      : p.event === 'error' ? 'error: ' + p.message
      : p.event === 'idle' ? p.message
      : p.event;
    return `[${t}] [${p.source}] ${detail}`;
  }
  const pushLog = (list, line) => { list.push(line); if (list.length > 300) list.shift(); };

  function onEvent(e) {
    const p = e || {};
    if (p.source === 'host') pushLog(st.log, tunnelLine(p));
    if (p.source === 'join') pushLog(st.tlog, tunnelLine(p));
    if (p.source === 'server') {
      if (p.event === 'log') { st.log.push(p.line); if (st.log.length > 200) st.log.shift(); learnOwnName(p.line); }
      if (p.event === 'guid') { st.guid = p.guid; st.phase = 'waiting-tunnel'; if (st.status) st.status.guid = p.guid; }
      if (p.event === 'players') st.players = p.count;
      if (p.event === 'exited') { st.phase = 'idle'; st.peers.clear(); setStatus('Your private server stopped.'); }
    } else if (p.source === 'host') {
      if (p.event === 'ready') { st.phase = 'hosting'; refreshStatus(); setStatus(st.form.public ? 'Server is up and listed publicly.' : 'Private server is up; Steam friends can join from their launcher.', 'ok'); }
      if (p.event === 'listed') setStatus('Server is up and listed publicly; anyone using BL Launcher can join.', 'ok');
      if (p.event === 'peer') { st.peers.set(p.steamId, p.name || p.steamId); st.lastPeerAt = Date.now(); }
      if (p.event === 'peer_left') st.peers.delete(p.steamId);
      if (p.event === 'error') st.error = 'Steam tunnel: ' + p.message;
    } else if (p.source === 'join') {
      if (p.event === 'connected' && st.joining) st.joining.phase = 'connected';
      if (p.event === 'error') { st.error = 'Steam tunnel: ' + p.message; st.joining = null; }
      if (p.event === 'exited') st.joining = null;
    }
    if (state.view === 'private') render();
  }

  /* ---------- drawing ---------- */

  const check = (ok, text, extra) => el('li', { class: 'pv-check ' + (ok ? 'ok' : 'bad') }, el('span', { class: 'pv-mark' }, ok ? '✓' : '✕'), el('span', {}, text), extra || null);
  const btn = (name, label, busyLabel, cls, onclick, disabled) =>
    el('button', { class: 'btn ' + (cls || ''), disabled: !!st.busy || !!disabled, onclick }, st.busy === name ? busyLabel : label);

  function requirements(s) {
    return el('section', { class: 'card pv-req' },
      el('h2', {}, 'Requirements'),
      el('ul', { class: 'pv-checks' },
        check(s && s.installed, 'Venice Unleashed installed', s && !s.installed ? el('span', { class: 'dim' }, ' — get it from veniceunleashed.net and sign in once') : null),
        check(s && s.tunnel, 'Steam tunnel (built into the launcher)'),
        check(s && s.hasKey, 'Server key (only for hosting)',
          el('span', {}, ' ', el('button', { class: 'btn btn-small', onclick: () => invoke('vu_open_instance').catch((e) => setStatus(String(e), 'error')) }, 'Open server folder'),
            el('span', { class: 'dim' }, ' — download server.key from veniceunleashed.net/keys into it')))),
      el('p', { class: 'hint' }, 'Steam must be running on both PCs. Players connect through Steam’s relay network, so nobody needs to open ports. Only your Steam friends can join, unless you list the server publicly.'));
  }

  function rotationEditor() {
    const mapOptions = (cur) => Object.keys(MAPS).map((id) => el('option', { value: id, selected: id === cur }, MAPS[id]));
    const modeOptions = (cur) => VU_MODES.map(([id, label]) => el('option', { value: id, selected: id === cur }, label));
    const rows = st.form.maps.map(([m, g], i) => el('div', { class: 'pv-map' },
      icon(Assets.map(m, '62x42'), 'map-thumb'),
      el('select', { onchange: (e) => { st.form.maps[i][0] = e.target.value; saveForm(); render(); } }, mapOptions(m)),
      el('select', { onchange: (e) => { st.form.maps[i][1] = e.target.value; saveForm(); } }, modeOptions(g)),
      el('button', { class: 'btn btn-small btn-ghost btn-icon', 'aria-label': 'Remove map', disabled: st.form.maps.length < 2,
        onclick: () => { st.form.maps.splice(i, 1); saveForm(); render(); } }, '✕')));
    return el('div', { class: 'pv-rotation' }, rows,
      el('button', { class: 'btn btn-small', disabled: st.form.maps.length >= 30,
        onclick: () => { st.form.maps.push(['MP_001', 'ConquestLarge0']); saveForm(); render(); } }, '+ Add map'));
  }

  function hostCard(s) {
    const running = s && s.serverRunning;
    const f = st.form;
    const field = (label, input) => el('label', { class: 'pv-field' }, el('span', {}, label), input);
    const text = (key, attrs) => el('input', Object.assign({ class: 'settings-input', value: f[key], disabled: running,
      oninput: (e) => { f[key] = e.target.value; saveForm(); } }, attrs));
    const phaseText = {
      starting: 'Starting the Venice Unleashed server…',
      'waiting-guid': 'Waiting for the server to register with Venice Unleashed…',
      'waiting-tunnel': 'Server registered, opening the Steam tunnel…',
      hosting: f.public
        ? 'Hosting publicly. It appears under “Public servers” for everyone using BL Launcher' + (st.players ? ` · ${st.players} playing` : '') + '.'
        : 'Hosting. Your Steam friends see this server under “Friends’ servers” in their launcher.' + (st.players ? ` · ${st.players} playing` : ''),
    }[st.phase];
    return el('section', { class: 'card' },
      el('div', { class: 'settings-head' }, el('h2', {}, 'Host a server'),
        running ? el('span', { class: 'pill pill-ok' }, st.phase === 'hosting' ? 'Online' : 'Starting') : null),
      el('div', { class: 'pv-form' },
        field('Server name', text('name', { maxlength: 64 })),
        field('Password (optional)', text('password', { maxlength: 32, type: 'text', placeholder: 'No password' })),
        field('Max players', el('select', { disabled: running, onchange: (e) => { f.maxPlayers = +e.target.value; saveForm(); } },
          [8, 12, 16, 24, 32, 40, 48, 64].map((n) => el('option', { value: n, selected: +f.maxPlayers === n }, String(n)))))),
      el('label', { class: 'check pv-public' },
        el('input', { type: 'checkbox', checked: !!f.public, disabled: running, onchange: (e) => { f.public = e.target.checked; saveForm(); render(); } }),
        el('span', {}, 'List publicly — anyone using BL Launcher can see and join this server, not only your Steam friends')),
      botsSection(running),
      el('h3', { class: 'pv-sub' }, 'Map rotation'),
      running ? el('p', { class: 'dim' }, f.maps.map(([m, g]) => `${MAPS[m] || m} · ${(VU_MODES.find((x) => x[0] === g) || [0, g])[1]}`).join('   →   ')) : rotationEditor(),
      phaseText ? el('p', { class: 'pv-phase' }, running && st.phase !== 'hosting' ? el('span', { class: 'spinner small', 'aria-hidden': 'true' }) : null, phaseText) : null,
      running && !s.guid ? el('div', { class: 'settings-row' },
        el('input', { class: 'settings-input', id: 'pv-guid', placeholder: 'Server GUID (if it doesn’t appear by itself, copy it from the log)', spellcheck: 'false' }),
        el('button', { class: 'btn btn-small', onclick: () => act('guid', () => invoke('vu_set_guid', { guid: $('pv-guid').value })) }, 'Use GUID')) : null,
      st.peers.size ? el('p', {}, el('strong', {}, `Connected (${st.peers.size}): `), [...st.peers.values()].join(', ')) : null,
      el('div', { class: 'settings-row' },
        running ? btn('own', 'Join my server', 'Starting VU…', 'btn-primary', () => act('own', async () => {
          st.ownJoinAt = Date.now();
          await invoke('vu_join_own', { password: f.password || null });
          setStatus('Venice Unleashed is starting and joining your server…');
        }), !s.guid) : null,
        running
          ? btn('stop', 'Stop server', 'Stopping…', 'btn-danger', () => act('stop', () => invoke('vu_host_stop')))
          : btn('start', 'Start server', 'Starting…', 'btn-primary', () => act('start', async () => {
            st.log = []; st.guid = ''; st.phase = 'starting';
            st.players = 0;
            await invoke('vu_host_start', { opts: { name: f.name, password: f.password, maxPlayers: +f.maxPlayers, maps: f.maps, public: !!f.public, bots: botOpts() } });
            st.phase = 'waiting-guid';
          }), !(s && s.installed && s.hasKey && s.tunnel)),
        el('button', { class: 'btn btn-small btn-ghost', onclick: () => { st.showLog = !st.showLog; render(); } }, st.showLog ? 'Hide log' : 'Show log'),
        st.log.length ? el('button', { class: 'btn btn-small btn-ghost', onclick: () => navigator.clipboard.writeText(st.log.join('\n')).then(() => setStatus('Server log copied', 'ok'), () => {}) }, 'Copy log') : null),
      st.showLog ? el('pre', { class: 'pv-log' }, st.log.length ? st.log.join('\n') : 'No output yet.') : null);
  }

  /* ---------- bots (fun-bots) ---------- */

  // The host's Venice Unleashed name: VU doesn't store it anywhere readable, so it is learned
  // from the first player who connects after "Join my server" without coming through Steam.
  const NAME_KEY = 'bl.vuName';
  const ownName = () => { try { return localStorage.getItem(NAME_KEY) || ''; } catch (e) { return ''; } };
  function learnOwnName(line) {
    const m = /Player '([^']+)' has established a connection/.exec(line || '');
    if (!m || !st.ownJoinAt || Date.now() - st.ownJoinAt > 180000) return;
    if (st.lastPeerAt && Date.now() - st.lastPeerAt < 8000) return;   // that one came through the tunnel
    st.ownJoinAt = 0;
    if (ownName() === m[1]) return;
    try { localStorage.setItem(NAME_KEY, m[1]); } catch (e) { /* ignore */ }
    if (botForm().on) setStatus(`Your VU name is ${m[1]}; it is now a bot admin. Restart the server once so F12 (bot menu) works.`, 'ok');
    render();
  }
  const adminList = () => [...new Set([ownName(), ...String(botForm().admins || '').split(',')].map((x) => x.trim()).filter(Boolean))];

  const BOT_MODES = [['fill', 'Fill the server (bots leave as players join)'], ['fixed', 'Fixed number of bots'], ['balanced', 'Balance the teams']];
  const BOT_DIFFS = [['easy', 'Easy'], ['normal', 'Normal'], ['hard', 'Hard'], ['expert', 'Expert']];
  const botForm = () => (st.form.bots = Object.assign({ on: false, count: 12, mode: 'fill', difficulty: 'normal', admins: '' }, st.form.bots || {}));
  const botOpts = () => {
    const b = botForm();
    return b.on && st.bots && st.bots.installed ? { count: +b.count, mode: b.mode, difficulty: b.difficulty, admins: adminList() } : null;
  };

  async function installBots() {
    st.botsProgress = { stage: 'checking' };
    render();
    try {
      const version = await invoke('vu_bots_install');
      setStatus('fun-bots ' + version + ' installed', 'ok');
    } catch (err) {
      st.error = 'fun-bots: ' + err;
    }
    st.botsProgress = null;
    await refreshStatus();
  }

  function botsSection(running) {
    const b = botForm();
    const info = st.bots;
    const p = st.botsProgress;
    const progressText = p && ({
      checking: 'Checking GitHub…',
      download: `Downloading… ${Math.round((p.done || 0) / 1048576)} / ${p.total ? Math.round(p.total / 1048576) : '~115'} MB`,
      extract: 'Extracting…',
      done: 'Installed',
    }[p.stage] || '…');
    const select = (key, options, label) => el('label', { class: 'pv-field' }, el('span', {}, label),
      el('select', { disabled: running || !b.on, onchange: (e) => { b[key] = key === 'count' ? +e.target.value : e.target.value; saveForm(); } },
        options.map(([v, t]) => el('option', { value: v, selected: String(b[key]) === String(v) }, t))));
    return el('div', { class: 'pv-bots' },
      el('h3', { class: 'pv-sub' }, 'Bots'),
      !info || !info.installed
        ? el('div', { class: 'settings-row' },
          el('span', { class: 'dim' }, 'Bots come from the fun-bots mod (github.com/Joe91/fun-bots), about 120 MB.'),
          el('button', { class: 'btn btn-small', disabled: !!p || running, onclick: installBots }, p ? el('span', {}, el('span', { class: 'spinner small', 'aria-hidden': 'true' }), progressText) : 'Install fun-bots'))
        : [
          el('div', { class: 'settings-row' },
            el('label', { class: 'check' },
              el('input', { type: 'checkbox', checked: !!b.on, disabled: running, onchange: (e) => { b.on = e.target.checked; saveForm(); render(); } }),
              el('span', {}, 'Add bots')),
            el('span', { class: 'dim' }, 'fun-bots ' + info.version),
            el('button', { class: 'btn btn-small btn-ghost', disabled: !!p || running, onclick: installBots }, p ? progressText : 'Update')),
          b.on ? el('div', { class: 'pv-form' },
            select('count', [4, 8, 12, 16, 20, 24, 32, 40, 48, 60].map((n) => [n, String(n)]), 'Number of bots'),
            select('mode', BOT_MODES, 'Mode'),
            select('difficulty', BOT_DIFFS, 'Difficulty')) : null,
          b.on ? el('label', { class: 'pv-field pv-admins' }, el('span', {}, 'Bot menu (F12) admins — Venice Unleashed names, comma separated'),
            el('input', { class: 'settings-input', value: b.admins || '', disabled: running, placeholder: ownName() ? ownName() + ' (you), …' : 'e.g. PlayerOne, PlayerTwo',
              oninput: (e) => { b.admins = e.target.value; saveForm(); } })) : null,
          b.on ? el('p', { class: 'hint' },
            (ownName() ? `You (${ownName()}) are always an admin. ` : 'Your own name is added automatically the first time you use “Join my server” (then restart the server once). ')
            + 'Bots only move on maps fun-bots has paths for (most original and DLC maps). Settings saved in the F12 menu override these.') : null,
        ]);
  }

  function publicCard(s) {
    const list = st.publicList || [];
    const canJoin = s && s.installed && s.tunnel && !s.serverRunning;
    const label = (h) => {
      const [m, g] = String(h.map || '').split(' ');
      return [MAPS[m] || m, (VU_MODES.find((x) => x[0] === g) || [0, g])[1]].filter(Boolean).join(' · ');
    };
    return el('section', { class: 'card' },
      el('div', { class: 'settings-head' }, el('h2', {}, 'Public servers'),
        el('button', { class: 'btn btn-small', disabled: st.publicLoading, onclick: loadPublic }, st.publicLoading ? 'Checking Steam…' : 'Refresh')),
      el('p', { class: 'hint' }, 'Servers that BL Launcher users listed publicly. You connect through Steam, so nobody needs open ports.'),
      st.publicError ? el('p', { class: 'detail-error' }, st.publicError) : null,
      st.publicList == null && !st.publicLoading ? el('p', { class: 'dim' }, 'Press Refresh to load the list.') : null,
      st.publicList && !list.length ? el('p', { class: 'dim' }, 'No public servers right now.') : null,
      list.length ? el('ul', { class: 'pv-friends' }, list.map((h) => el('li', {},
        h.map ? icon(Assets.map(String(h.map).split(' ')[0], '62x42'), 'map-thumb') : null,
        el('div', { class: 'two-line' },
          el('strong', {}, (h.password ? '🔒 ' : '') + (h.name || 'Server')),
          el('span', { class: 'dim' }, [label(h), 'Hosted by ' + h.player].filter(Boolean).join(' · '))),
        el('span', { class: 'num' }, `${h.players} / ${h.max || '?'}`),
        h.mine ? el('span', { class: 'pill pill-ok' }, 'Your server') : [
          h.password ? el('input', { class: 'settings-input pv-pw', id: 'pv-pw-' + h.steamId, placeholder: 'Password', maxlength: 32 }) : null,
          btn('join-' + h.steamId, 'Join', 'Joining…', 'btn-primary btn-small', () => act('join-' + h.steamId, async () => {
            const password = $('pv-pw-' + h.steamId) ? $('pv-pw-' + h.steamId).value : '';
            st.joining = { name: h.name || h.player, phase: 'tunnel' };
            await invoke('vu_join', { steamId: h.steamId, guid: h.guid, password: password || null });
            setStatus('Venice Unleashed is starting and connecting through Steam…');
          }), !canJoin),
        ]))) : null);
  }

  function joinCard(s) {
    const list = st.friends || [];
    const joinBtn = (h) => btn('join-' + h.steamId, 'Join', 'Joining…', 'btn-primary btn-small', () => act('join-' + h.steamId, async () => {
      const password = $('pv-pw-' + h.steamId) ? $('pv-pw-' + h.steamId).value : '';
      st.joining = { name: h.name || h.player, phase: 'tunnel' };
      await invoke('vu_join', { steamId: h.steamId, guid: h.guid, password: password || null });
      setStatus('Venice Unleashed is starting and connecting through Steam…');
    }), !(s && s.installed && s.tunnel) || (s && s.serverRunning));
    return el('section', { class: 'card' },
      el('div', { class: 'settings-head' }, el('h2', {}, 'Friends’ servers'),
        el('button', { class: 'btn btn-small', disabled: st.friendsLoading, onclick: loadFriends }, st.friendsLoading ? 'Checking Steam…' : 'Refresh')),
      st.friendsError ? el('p', { class: 'detail-error' }, st.friendsError) : null,
      st.friends == null && !st.friendsLoading ? el('p', { class: 'dim' }, 'Press Refresh to see which Steam friends are hosting.') : null,
      st.friends && !list.length ? el('p', { class: 'dim' }, 'None of your Steam friends is hosting right now.') : null,
      list.length ? el('ul', { class: 'pv-friends' }, list.map((h) => el('li', {},
        el('div', { class: 'two-line' }, el('strong', {}, h.name || 'Private server'), el('span', { class: 'dim' }, 'Hosted by ' + h.player)),
        el('input', { class: 'settings-input pv-pw', id: 'pv-pw-' + h.steamId, placeholder: 'Password', maxlength: 32 }),
        joinBtn(h)))) : null,
      st.joining ? el('div', { class: 'settings-row' },
        el('span', {}, st.joining.phase === 'connected' ? `Connected to ${st.joining.name} through Steam.` : `Opening the Steam tunnel to ${st.joining.name}…`),
        btn('leave', 'Close tunnel', 'Closing…', 'btn-small', () => act('leave', () => invoke('vu_join_stop')))) : null,
      st.tlog.length ? el('details', { class: 'pv-manual', open: !!st.tlogOpen, ontoggle: (e) => { st.tlogOpen = e.target.open; } },
        el('summary', {}, 'Tunnel log'),
        el('pre', { class: 'pv-log' }, st.tlog.join('\n')),
        el('button', { class: 'btn btn-small', onclick: () => navigator.clipboard.writeText(st.tlog.join('\n')).then(() => setStatus('Tunnel log copied', 'ok'), () => {}) }, 'Copy log')) : null,
      el('details', { class: 'pv-manual' },
        el('summary', {}, 'Join with a Steam ID and server GUID'),
        el('div', { class: 'settings-row' },
          ['steamId', 'guid', 'password'].map((k) => el('input', {
            class: 'settings-input', value: st.manual[k], placeholder: { steamId: 'Host Steam ID (64-bit)', guid: 'Server GUID', password: 'Password (optional)' }[k],
            oninput: (e) => { st.manual[k] = e.target.value.trim(); },
          })),
          btn('join-manual', 'Join', 'Joining…', 'btn-small', () => act('join-manual', async () => {
            st.joining = { name: 'the server', phase: 'tunnel' };
            await invoke('vu_join', { steamId: st.manual.steamId, guid: st.manual.guid, password: st.manual.password || null });
          }), !(s && s.installed && s.tunnel)))));
  }

  function render() {
    const body = $('private-body');
    if (!body) return;
    const s = st.status;
    body.replaceChildren(...[
      el('div', { class: 'pv-intro' },
        el('h1', {}, 'Private servers'),
        el('p', { class: 'dim' }, 'Host a Battlefield 3 server with Venice Unleashed for your Steam friends, or join one of theirs. Venice Unleashed servers run separately from Battlelog.')),
      st.error ? el('p', { class: 'detail-error' }, st.error) : null,
      requirements(s), hostCard(s), publicCard(s), joinCard(s)].filter(Boolean));
  }

  return {
    init() {
      window.__TAURI__.event.listen('vu', (e) => onEvent(e.payload));
      window.__TAURI__.event.listen('bots', (e) => { st.botsProgress = e.payload; if (state.view === 'private') render(); });
    },
    show() { render(); refreshStatus(); if (st.friends == null) loadFriends(); if (st.publicList == null) loadPublic(); },
    refresh() { refreshStatus(); loadFriends(); loadPublic(); },
  };
})();
