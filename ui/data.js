'use strict';

// Battlelog'un BF3 sunucu tarayıcısındaki sabit veriler (kimlikler Battlelog'un kendi değerleri).

const MAPS = {
  MP_001: 'Grand Bazaar', MP_003: 'Tehran Highway', MP_007: 'Caspian Border',
  MP_011: 'Seine Crossing', MP_012: 'Operation Firestorm', MP_013: 'Damavand Peak',
  MP_017: 'Noshahr Canals', MP_018: 'Kharg Island', MP_Subway: 'Operation Métro',
  XP1_001: 'Strike at Karkand', XP1_002: 'Gulf of Oman', XP1_003: 'Sharqi Peninsula',
  XP1_004: 'Wake Island', XP2_Factory: 'Scrapmetal', XP2_Office: 'Operation 925',
  XP2_Palace: 'Donya Fortress', XP2_Skybar: 'Ziba Tower', XP3_Alborz: 'Alborz Mountains',
  XP3_Desert: 'Bandar Desert', XP3_Shield: 'Armored Shield', XP3_Valley: 'Death Valley',
  XP4_FD: 'Markaz Monolith', XP4_Parl: 'Azadi Palace', XP4_Quake: 'Epicenter',
  XP4_Rubble: 'Talah Market', XP5_001: 'Operation Riverside', XP5_002: 'Nebandan Flats',
  XP5_003: 'Kiasar Railroad', XP5_004: 'Sabalan Pipeline',
};

/* ---------- görseller ----------
   Harita resimleri ve paket rozetleri Battlelog'un kendi CDN'inden çalışma anında
   yüklenir; uygulamaya gömülmez. Ön ek Rust tarafından sağlanır (static_prefix). */

const Assets = {
  prefix: '',
  /** boyut: '30x21' | '62x42' | '146x79' | '992x164' */
  map(id, size) {
    return this.prefix && id ? `${this.prefix}/public/base/bf3/map_images/${size}/${String(id).toLowerCase()}.jpg` : '';
  },
  /** Küçük paket rozeti (ör. "CQ"); ana oyunun rozeti yoktur. */
  expansionTag(id) {
    return this.prefix && +id ? `${this.prefix}/public/common/tags/expansion/${+id}.gif` : '';
  },
  /** Paketin yazılı logosu. */
  /** Country flag Battlelog uses in the server browser (lower-case ISO code). */
  flag(cc) {
    return this.prefix && /^[a-z]{2}$/i.test(cc || '') ? `${this.prefix}/public/common/flags/${String(cc).toLowerCase()}.gif` : '';
  },
  expansionLogo(id) {
    return this.prefix ? `${this.prefix}/public/serverguide/bf3/filter-${+id}.png` : '';
  },
};

/** Yüklenemeyen görsel yer kaplamasın diye kendini kaldırır. */
/** Remote game images go through the app's disk cache (imgcache.rs): first load downloads,
 *  later loads (also after restarts) come from disk. */
const CACHED_HOSTS = /^https:\/\/(cdn\.battlelog\.com|d34ymitoc1pg7m\.cloudfront\.net|secure\.gravatar\.com)\//;
function cached(url) {
  return url && CACHED_HOSTS.test(url) ? 'http://blimg.localhost/?u=' + encodeURIComponent(url) : url;
}

function icon(src, cls, alt) {
  if (!src) return null;
  src = cached(src);
  const img = document.createElement('img');
  img.className = cls;
  img.alt = alt || '';
  if (alt) img.title = alt;
  img.loading = 'lazy';
  img.draggable = false;
  img.addEventListener('error', () => img.remove());
  img.src = src;
  return img;
}

// Harita kimliğinin ön eki -> genişleme paketi
const MAP_GROUPS = [
  ['MP_', 'Battlefield 3'], ['XP1_', 'Back to Karkand'], ['XP2_', 'Close Quarters'],
  ['XP3_', 'Armored Kill'], ['XP4_', 'Aftermath'], ['XP5_', 'End Game'],
];

// Battlelog'daki sırayla
const MODE_LIST = [
  [64, 'Conquest Large'], [1, 'Conquest'], [128, 'Conquest Assault Large'], [256, 'Conquest Assault'],
  [2, 'Rush'], [4, 'Squad Rush'], [8, 'Squad Deathmatch'], [32, 'Team Deathmatch'],
  [2048, 'TDM Close Quarters'], [512, 'Gun Master'], [1024, 'Domination'],
  [131072, 'Tank Superiority'], [4194304, 'Scavenger'], [524288, 'Capture the Flag'],
  [8388608, 'Air Superiority'],
];
const MODES = Object.fromEntries(MODE_LIST);

const PRESETS = { 1: 'Normal', 2: 'Hardcore', 4: 'Infantry Only' };

const EXPANSIONS = [
  [0, 'Battlefield 3'], [512, 'Back to Karkand'], [2048, 'Close Quarters'],
  [4096, 'Armored Kill'], [8192, 'Aftermath'], [16384, 'End Game'],
];

const GAME_SIZES = [[16, '16'], [24, '24'], [32, '32'], [48, '48'], [64, '64'], [0, 'Other']];

// "Free slots": sunucuda kaç boş yer olduğu
const FREE_SLOTS = [[16, 'Full'], [1, '1-5'], [2, '6-10'], [4, '10+'], [8, 'Empty']];

const DETAILS = [
  ['premium', 'Premium'], ['ranked', 'Ranked'], ['mapRotation', 'Map rotation'],
  ['modeRotation', 'Game mode rotation'], ['password', 'Password protected'],
];

const REGIONS = {
  1: 'North America', 2: 'South America', 4: 'Antarctica', 8: 'Africa',
  16: 'Europe', 32: 'Asia', 64: 'Oceania',
};

// Gelişmiş ayarlar: aç/kapa olanlar
const ADVANCED_BOOL = [
  ['vffi', 'Friendly fire'], ['vvsa', 'Vehicles'], ['vkca', 'Kill cam'],
  ['vmin', 'Minimap'], ['vmsp', 'Minimap spotting'], ['v3sp', '3D spotting'],
  ['vhud', 'HUD'], ['vnta', 'Enemy name tags'], ['vrhe', 'Regenerative health'],
  ['v3ca', '3rd person vehicle cam'], ['vaba', 'Team balance'], ['osls', 'Squad leader spawn only'],
];

// Gelişmiş ayarlar: [anahtar, ad, en az, en çok]
const ADVANCED_RANGE = [
  ['vgmc', 'Tickets %', 0, 5000], ['vbdm', 'Bullet damage %', 1, 100],
  ['vshe', 'Soldier health %', 1, 100], ['vprt', 'Respawn time %', 0, 100],
  ['vpmd', 'Man down time %', 0, 100], ['vvsd', 'Vehicle spawn delay %', 0, 500],
  ['vnit', 'Idle kick (s)', 0, 1000], ['vtkc', 'Team kills before kick', 0, 100],
  ['vtkk', 'Kicks before ban', 0, 100],
];
