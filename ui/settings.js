'use strict';

// Settings dialog (gear button, top right): game folder, the hudfix mod,
// PunkBuster Services and the image cache.
const Settings = (() => {
  const DIR_KEY = 'bl.gameDir.v1';
  const st = { info: null, latest: null, latestError: '', cache: null, busy: '', error: '', loading: false };

  const customDir = () => { try { return localStorage.getItem(DIR_KEY) || null; } catch (e) { return null; } };
  const setCustomDir = (v) => { try { if (v) localStorage.setItem(DIR_KEY, v); else localStorage.removeItem(DIR_KEY); } catch (e) { /* ignore */ } };
  const args = (extra) => Object.assign({ dir: customDir() }, extra || {});

  const fmtBytes = (n) => (n >= 1 << 20 ? (n / (1 << 20)).toFixed(1) + ' MB' : Math.round(n / 1024) + ' KB');
  const fmtDate = (s) => { const d = new Date(s); return Number.isNaN(+d) ? '' : d.toLocaleDateString('en-US', { year: 'numeric', month: 'short', day: 'numeric' }); };

  async function load() {
    st.loading = true;
    render();
    try {
      [st.info, st.cache] = await Promise.all([
        invoke('game_tools_status', args()),
        invoke('image_cache_info').catch(() => null),
      ]);
      st.steam = await invoke('steam_launch_status').catch(() => null);
      st.perf = await invoke('perf_settings').catch(() => null);
    } catch (err) {
      st.error = String(err);
    }
    st.loading = false;
    render();
    if (!st.latest) {
      invoke('hudfix_latest').then((r) => { st.latest = r; st.latestError = ''; }, (e) => { st.latestError = String(e); }).finally(render);
    }
  }

  async function run(name, fn, okText) {
    if (st.busy) return;
    st.busy = name;
    st.error = '';
    render();
    try {
      await fn();
      if (okText) setStatus(okText, 'ok');
    } catch (err) {
      st.error = String(err);
    }
    st.busy = '';
    await load();
  }

  const pill = (text, kind) => el('span', { class: 'pill pill-' + kind }, text);
  const busyBtn = (name, label, busyLabel, cls, onclick, disabled) =>
    el('button', { class: 'btn btn-small ' + (cls || ''), disabled: !!st.busy || disabled, onclick },
      st.busy === name ? [el('span', { class: 'spinner small', 'aria-hidden': 'true' }), busyLabel] : label);

  function folderSection(i) {
    const input = el('input', {
      class: 'settings-input', type: 'text', spellcheck: 'false', placeholder: (i && i.detected) || 'C:\\Program Files\\EA Games\\Battlefield 3',
      value: customDir() || '',
      'aria-label': 'Battlefield 3 folder',
    });
    const apply = () => { setCustomDir(input.value.trim()); load(); };
    input.addEventListener('keydown', (e) => { if (e.key === 'Enter') apply(); });
    return el('section', { class: 'settings-section' },
      el('h3', {}, 'Battlefield 3 folder'),
      i && i.found
        ? el('p', { class: 'settings-line' },
          el('span', { class: 'mono' }, i.dir),
          i.version ? el('span', { class: 'dim' }, ' · v' + i.version) : null,
          customDir() ? null : el('span', { class: 'dim' }, ' · detected automatically'))
        : el('p', { class: 'detail-error' }, (i && i.error) || 'Battlefield 3 folder not found.'),
      el('div', { class: 'settings-row' },
        input,
        el('button', { class: 'btn btn-small', onclick: apply }, 'Use'),
        customDir() ? el('button', { class: 'btn btn-small btn-ghost', onclick: () => { setCustomDir(''); load(); } }, 'Auto-detect') : null,
        i && i.found ? el('button', { class: 'btn btn-small', onclick: () => invoke('open_game_folder', args()).catch((e) => setStatus(String(e), 'error')) }, 'Open folder') : null));
  }

  function hudfixSection(i) {
    const h = (i && i.hudfix) || {};
    const latest = st.latest;
    const outdated = h.installed && latest && h.release && h.release.updated && latest.updated && h.release.updated !== latest.updated;
    const unknownVersion = h.installed && !h.release;
    let status;
    if (!i || !i.found) status = pill('Game not found', 'off');
    else if (h.installed && outdated) status = pill('Update available', 'warn');
    else if (h.suspended) status = pill('Installed · off for PunkBuster', 'warn');
    else if (h.installed) status = pill('Installed', 'ok');
    else status = pill('Not installed', 'off');

    const blocked = !i || !i.found || i.running;
    return el('section', { class: 'settings-section' },
      el('div', { class: 'settings-head' }, el('h3', {}, 'HUD fix'), status),
      el('p', { class: 'settings-desc' },
        'Scales the in-game HUD to your resolution (BF3 draws it at 720p) and adds size, opacity and colour options for each HUD element, plus sight, FOV and colour-grading options. ',
        'Its options are in the game under Options → Gameplay (HUD, AIM, TAGS, VEHICLE pages).'),
      el('p', { class: 'hint' },
        'The game doesn’t start on PunkBuster servers with this mod, so the launcher turns it off when you join one and back on for servers without PunkBuster.'),
      el('p', { class: 'settings-line dim' },
        'Mod by Bartis1313 · github.com/Bartis1313/bf3-hudfix',
        latest ? ` · latest release “${latest.tag}”, ${fmtDate(latest.updated || latest.published)}` : '',
        h.installed && h.release ? ` · installed ${fmtDate(h.release.updated)}` : '',
        unknownVersion ? ' · installed outside the launcher' : ''),
      st.latestError ? el('p', { class: 'hint' }, 'Couldn’t check GitHub for updates: ' + st.latestError) : null,
      i && i.found && !i.supported ? el('p', { class: 'detail-error' },
        `This mod supports only bf3.exe ${'1.6.0.0'}; your game is ${i.version || 'an unknown version'}.`) : null,
      i && i.running ? el('p', { class: 'hint' }, 'Close Battlefield 3 to install or remove the mod.') : null,
      el('div', { class: 'settings-row' },
        !h.installed
          ? busyBtn('hud-install', 'Install', 'Installing…', 'btn-primary', () => run('hud-install', () => invoke('hudfix_install', args()), 'HUD fix installed'), blocked || (i && !i.supported))
          : [
            outdated || unknownVersion ? busyBtn('hud-install', 'Update', 'Updating…', 'btn-primary', () => run('hud-install', () => invoke('hudfix_install', args()), 'HUD fix updated'), blocked) : null,
            busyBtn('hud-remove', 'Uninstall', 'Removing…', 'btn-danger', () => run('hud-remove', () => invoke('hudfix_uninstall', args()), 'HUD fix removed; the original game file is back'), blocked),
          ]));
  }

  function pbSection(i) {
    const pb = (i && i.punkbuster) || {};
    const svc = (s) => ({ running: 'running', stopped: 'installed', missing: 'missing' }[s] || '—');
    const ok = pb.serviceA && pb.serviceA !== 'missing';
    return el('section', { class: 'settings-section' },
      el('div', { class: 'settings-head' }, el('h3', {}, 'PunkBuster'), i ? (ok ? pill('Installed', 'ok') : pill('Not installed', 'bad')) : null),
      el('p', { class: 'settings-desc' },
        'Most Battlefield 3 servers run PunkBuster and kick players without it. Install or repair PunkBuster Services if you get PunkBuster kicks or errors.'),
      i ? el('p', { class: 'settings-line dim' },
        `PnkBstrA service: ${svc(pb.serviceA)} · PnkBstrB: ${pb.serviceB === 'missing' && ok ? 'created while the game runs' : svc(pb.serviceB)}`,
        i.found ? ` · game PB files: ${pb.files ? 'present' : 'missing'}` : '') : null,
      el('p', { class: 'hint' },
        'Uses the installer signed by Even Balance (downloaded from evenbalance.com, or the copy that came with the game). Windows asks for administrator permission. Installing means you accept the PunkBuster EULA.'),
      el('div', { class: 'settings-row' },
        busyBtn('pb', ok ? 'Repair PunkBuster' : 'Install PunkBuster', 'Waiting for the installer…', ok ? '' : 'btn-primary',
          () => run('pb', () => invoke('pb_install', args()), 'PunkBuster installer finished')),
        busyBtn('pbsetup', 'Update PunkBuster files', 'PBSetup is open…', '', () => run('pbsetup', async () => {
          if (i && i.found) { try { await navigator.clipboard.writeText(i.dir); } catch (e) { /* clipboard unavailable */ } }
          await invoke('pb_setup');
        }, 'PBSetup closed'))),
      el('p', { class: 'hint' },
        'Update PunkBuster files opens Even Balance’s PBSetup, which updates the game’s PunkBuster files when PunkBuster can’t update itself. ',
        'In PBSetup click “Add a Game”, choose Battlefield 3',
        i && i.found ? ' and paste the game folder (already copied)' : '',
        ', then click “Update PunkBuster”.'));
  }

  function steamSection() {
    const sl = st.steam;
    let status = null;
    if (sl && sl.steam === false) status = pill('Steam not found', 'off');
    else if (sl && sl.account === false) status = pill('No Steam account', 'off');
    else if (sl) status = sl.enabled ? pill('On', 'ok') : pill('Off', 'off');
    const usable = sl && sl.steam && sl.account;
    return el('section', { class: 'settings-section' },
      el('div', { class: 'settings-head' }, el('h3', {}, 'Open from Steam'), status),
      el('p', { class: 'settings-desc' },
        'Pressing Play on Battlefield 3 in Steam opens BL Launcher instead of the Battlelog website. Joining servers keeps working as before: those game starts are passed straight through.'),
      sl && sl.otherPath ? el('p', { class: 'detail-error' }, 'Steam points to a BL Launcher in another folder (it was moved). Turn this on again to use this copy.') : null,
      el('p', { class: 'hint' },
        'This sets the Steam launch option for Battlefield 3 to start this exe (so keep it where it is). Steam is closed and started again for the change, and your other launch options' +
        (sl && sl.option ? ` (${sl.option.replace(/^"[^"]*bl-launcher[^"]*"\s*%command%\s*/i, '') || 'none'})` : '') + ' are kept.'),
      el('div', { class: 'settings-row' },
        sl && sl.enabled
          ? busyBtn('steam', 'Turn off', 'Restarting Steam…', '', () => run('steam', () => invoke('steam_launch_setup', { enable: false }), 'Steam opens Battlefield 3 normally again'), !usable)
          : busyBtn('steam', sl && sl.running ? 'Turn on (restarts Steam)' : 'Turn on', 'Restarting Steam…', 'btn-primary', () => run('steam', () => invoke('steam_launch_setup', { enable: true }), 'Play in Steam now opens BL Launcher'), !usable)));
  }

  function perfSection() {
    const on = !!(st.perf && st.perf.hardwareAcceleration);
    return el('section', { class: 'settings-section' },
      el('div', { class: 'settings-head' }, el('h3', {}, 'Performance'), st.perf ? (on ? pill('Hardware acceleration on', 'ok') : pill('Low memory', 'ok')) : null),
      el('p', { class: 'settings-desc' },
        'Hardware acceleration draws the launcher with the graphics card. It is off by default: the launcher then uses about 85 MB less memory and still runs smoothly. Turn it on if scrolling feels slow.'),
      el('div', { class: 'settings-row' },
        busyBtn('perf', on ? 'Turn off hardware acceleration' : 'Turn on hardware acceleration', 'Restarting…', '',
          () => run('perf', () => invoke('set_hardware_acceleration', { on: !on })))),
      el('p', { class: 'hint' }, 'The launcher restarts to apply this (a running private server is stopped).'));
  }

  function licenseSection() {
    return el('section', { class: 'settings-section' },
      el('h3', {}, 'Product key prompt'),
      el('p', { class: 'settings-desc' },
        'If Battlefield 3 asks for a product key although you own it (Steam / EA app), EA’s license file for it is broken. ',
        'This button repairs it.'),
      el('p', { class: 'hint' },
        'Closes the game, moves Battlefield 3’s license file out of C:\\ProgramData\\Electronic Arts\\EA Services\\License (into a backup folder there, nothing is deleted) and restarts the EA app, which writes a new one.'),
      el('div', { class: 'settings-row' },
        busyBtn('license', 'Repair EA license', 'Repairing…', '', () => run('license', async () => {
          const moved = await invoke('fix_ea_license');
          setStatus('EA license repaired (' + moved.join(', ') + ' moved). Start the game again.', 'ok');
        }))));
  }

  function cacheSection() {
    const c = st.cache;
    return el('section', { class: 'settings-section' },
      el('div', { class: 'settings-head' }, el('h3', {}, 'Image cache'),
        c ? el('span', { class: 'dim' }, `${num0(c[1])} files · ${fmtBytes(c[0])}`) : null),
      el('p', { class: 'settings-desc' }, 'Weapon, map, rank and other game images are kept on disk so pages load faster.'),
      el('div', { class: 'settings-row' },
        busyBtn('cache', 'Clear cache', 'Clearing…', '', () => run('cache', () => invoke('clear_image_cache'), 'Image cache cleared'))));
  }

  const num0 = (n) => Number(n || 0).toLocaleString('en-US');

  function render() {
    const body = $('settings-body');
    if (!body) return;
    const i = st.info;
    body.replaceChildren(...[
      st.error ? el('p', { class: 'detail-error settings-error' }, st.error) : null,
      !i && st.loading ? el('p', { class: 'hint' }, 'Loading…') : null,
      folderSection(i), steamSection(), hudfixSection(i), pbSection(i), licenseSection(), perfSection(), cacheSection()].filter(Boolean));
    body.querySelectorAll('section').forEach((s) => s.classList.toggle('is-loading', st.loading));
  }

  return {
    init() {
      $('settings').addEventListener('click', () => {
        st.error = '';
        $('settings-dialog').showModal();
        load();
      });
      $('settings-close').addEventListener('click', () => $('settings-dialog').close());
    },
  };
})();
