'use strict';

// Alt katılma çubuğu: Battlelog'un sunucuya katılırken ve oyundayken gösterdiği alt
// çubuğun (unified game manager) launcher'daki karşılığı. Durum gizli Battlelog
// penceresinden gelir (session.js → "ugm" bildirimi); düğmeler Battlelog'un aynı
// düğmelerine tıklar (ugm_action).
const Ugm = (() => {
  // Battlelog'un çubukta yazdığı mesajların Türkçesi; bilinmeyenler olduğu gibi gösterilir.
  const MESSAGES = {
    Initializing: 'Initializing…',
    'Reserving slot': 'Reserving slot…',
    'Reserving slot...': 'Reserving slot…',
    'Launching game': 'Launching game…',
    'Launching game...': 'Launching game…',
    'Starting game': 'Launching game…',
    'Connecting to server': 'Connecting to server…',
    'Connecting to server...': 'Connecting to server…',
    'Loading level': 'Loading level…',
    'Loading level...': 'Loading level…',
    'Waiting for level': 'Waiting for level…',
    'You are in queue': 'You are in queue',
    Matchmaking: 'Matchmaking…',
    'Waiting for player to join': 'Waiting for player to join…',
  };
  const tr = (m) => MESSAGES[String(m || '').trim()] || m || '';

  let cur = null;          // Battlelog'dan gelen son durum
  let dismissed = '';      // kullanıcı kapattıysa, aynı durum tekrar gelene kadar gizli

  const act = (action) => invoke('ugm_action', { action }).catch((err) => setStatus(String(err), 'error'));
  const btn = (label, cls, onclick, tip) => el('button', { class: 'btn btn-small ' + (cls || ''), onclick, 'data-tip': tip || null }, label);
  const closeBtn = (action) => el('button', {
    class: 'ugm-close', 'aria-label': 'Close', 'data-tip': 'Close',
    onclick: () => { dismissed = JSON.stringify(cur); act(action); render(); },
  }, '✕');

  function serverInfo(name, guid, map, mode) {
    return el('div', { class: 'ugm-server' },
      map ? icon(Assets.map(map, '62x42'), 'ugm-map') : null,
      el('div', { class: 'two-line' },
        el('button', {
          class: 'ugm-link', 'data-tip': 'Show server in the list',
          onclick: () => { if (typeof showServer === 'function') showServer(guid, name); },
        }, name || '—'),
        map || mode ? el('span', { class: 'dim' }, [map && mapName(map), mode && MODES[mode]].filter(Boolean).join(' · ')) : null));
  }

  function body(s) {
    const sv = s.server || {};
    // Hata / uyarı
    if (s.error || s.warning) {
      return [
        el('span', { class: 'ugm-icon ' + (s.error ? 'err' : 'warn') }, '!'),
        el('div', { class: 'ugm-text' }, el('strong', {}, s.error ? 'Error' : 'Warning'), el('span', { class: 'dim' }, tr(s.message))),
        el('div', { class: 'ugm-actions' },
          sv.guid ? btn('Reconnect', 'btn-primary', () => { dismissed = ''; join(sv.guid, null, { name: sv.name }); }) : null,
          closeBtn(s.buttons && s.buttons.includes('ugm-reset') ? 'reset' : 'close')),
      ];
    }
    // Oyunda
    if (s.playing && s.playing.serverGuid) {
      const p = s.playing;
      return [
        el('span', { class: 'ugm-icon live' }, '●'),
        el('div', { class: 'ugm-text' },
          el('strong', {}, +p.role === 4 ? 'Spectating in Battlefield 3 · PC' : 'Playing Battlefield 3 · PC'),
          el('span', { class: 'ugm-badges' },
            sv.punkbuster ? el('span', { class: 'tag' }, 'PunkBuster') : null,
            sv.fairfight ? el('span', { class: 'tag' }, 'FairFight') : null)),
        serverInfo(p.serverName, p.serverGuid, p.levelName, p.gameMode),
        el('div', { class: 'ugm-actions' },
          s.gotoGame && !s.focusGame ? btn('Go to game', 'btn-primary', () => act('goto_game')) : null,
          btn('Servers', '', () => setView('servers')),
          s.buttons && s.buttons.includes('ugm-close') ? closeBtn('close') : null),
      ];
    }
    if (s.online) {
      return [
        el('span', { class: 'ugm-icon live' }, '●'),
        el('div', { class: 'ugm-text' }, el('strong', {}, 'Online in Battlefield 3 · PC'), el('span', { class: 'dim' }, 'In the game menu')),
        el('div', { class: 'ugm-actions' },
          s.gotoGame && !s.focusGame ? btn('Go to game', 'btn-primary', () => act('goto_game')) : null,
          btn('Servers', '', () => setView('servers'))),
      ];
    }
    // Sırada
    if (s.state === 'launch_queue') {
      const pos = +s.queue;
      const premium = window.blExpansions && window.blExpansions.has(1024);
      return [
        el('span', { class: 'spinner', 'aria-hidden': 'true' }),
        el('div', { class: 'ugm-text' },
          el('strong', {}, pos > 0 ? `Position in queue: ${pos}` : 'You are in queue'),
          premium ? el('span', { class: 'ugm-premium' }, 'Premium prioritized') : null),
        sv.name ? serverInfo(sv.name, sv.guid, sv.map, sv.mapMode) : null,
        el('div', { class: 'ugm-actions' }, btn('Leave queue', 'btn-danger', () => act('leave_queue'))),
      ];
    }
    // Katılma sürüyor
    return [
      el('span', { class: 'spinner', 'aria-hidden': 'true' }),
      el('div', { class: 'ugm-text' }, el('strong', {}, tr(s.message) || 'Initializing…')),
      sv.name ? serverInfo(sv.name, sv.guid, sv.map, sv.mapMode) : null,
      el('div', { class: 'ugm-actions' }, closeBtn('close')),
    ];
  }

  function visible(s) {
    if (!s) return false;
    if (dismissed && dismissed === JSON.stringify(s)) return false;
    return !s.hidden || !!(s.playing && s.playing.serverGuid) || s.online || s.error || s.warning || s.state === 'launch_queue';
  }

  function render() {
    const bar = $('ugm');
    if (!bar) return;
    const show = visible(cur);
    bar.hidden = !show;
    if (show) bar.replaceChildren(el('div', { class: 'ugm-inner' }, body(cur)));
  }

  return {
    update(s) {
      if (dismissed && JSON.stringify(s) !== dismissed) dismissed = '';
      cur = s;
      render();
    },
    render,
  };
})();
