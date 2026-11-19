//! Friends: list with presence (`comcenter/initComcenter`), friend requests, and joining a
//! friend's server. Chat is left out on purpose (see TODO.md).

use serde_json::Value;

use crate::data;
use crate::session::{Session, BASE};

// Battlelog's userPresenceStates bits (the value can exceed 32 bits).
const ONLINE_WEB: u128 = 1;
const ONLINE_TABLET: u128 = 2;
const ONLINE_MOBILE: u128 = 4;
const ONLINE_GAME: u128 = 8;
const ONLINE_ORIGIN: u128 = 16;
const PLAYING_MP: u128 = 256;
const PLAYING_COOP: u128 = 512;
const PLAYING_ORIGIN: u128 = 1024;
const AWAY_WEB: u128 = 65536;
const AWAY_ORIGIN: u128 = 131072;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Group {
    Playing,
    Online,
    Away,
    Offline,
}

#[derive(Clone, Debug)]
pub struct JoinTarget {
    pub guid: String,
    pub server: String,
    pub friend_persona: String,
}

#[derive(Clone, Debug)]
pub struct Friend {
    pub user_id: String,
    pub username: String,
    pub gravatar: String,
    pub group: Group,
    pub text: String,
    pub join: Option<JoinTarget>,
}

#[derive(Clone, Debug, Default)]
pub struct Friends {
    pub friends: Vec<Friend>,
    pub requests: Vec<Friend>,
}

fn s(v: &Value) -> String {
    v.as_str()
        .map(String::from)
        .or_else(|| v.as_u64().map(|n| n.to_string()))
        .unwrap_or_default()
}

fn bits(v: &Value) -> u128 {
    v.as_u64()
        .map(u128::from)
        .or_else(|| v.as_str().and_then(|t| t.parse().ok()))
        .unwrap_or(0)
}

fn game_name(g: u64) -> &'static str {
    match g {
        1 => "Bad Company 2",
        2 => "Battlefield 3",
        2048 => "Battlefield 4",
        4096 => "Medal of Honor Warfighter",
        8192 => "Battlefield Hardline",
        _ => "another game",
    }
}

/// Group, description and (if any) the BF3 server to join, from a presence object.
fn describe(p: &Value) -> (Group, String, Option<JoinTarget>) {
    let b = bits(&p["presenceStates"]);
    let has = |bit: u128| b & bit != 0;
    if has(PLAYING_MP) {
        let pm = &p["playingMp"];
        let bf3 = pm["game"].as_u64() == Some(2) && pm["platform"].as_u64() == Some(1);
        if !bf3 {
            return (
                Group::Playing,
                format!("Playing {}", game_name(pm["game"].as_u64().unwrap_or(0))),
                None,
            );
        }
        let mode = pm["gameMode"]
            .as_u64()
            .map(|m| data::mode_name(m as u32).to_string())
            .unwrap_or_default();
        let level = pm["levelName"]
            .as_str()
            .map(|l| data::map_name(l).to_string())
            .unwrap_or_default();
        let server = s(&pm["serverName"]);
        let text = [server.clone(), level, mode]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let guid = s(&pm["serverGuid"]);
        let join = (!guid.is_empty()).then(|| JoinTarget {
            guid,
            server,
            friend_persona: s(&pm["personaId"]),
        });
        return (
            Group::Playing,
            if text.is_empty() {
                "Playing multiplayer".into()
            } else {
                text
            },
            join,
        );
    }
    if has(PLAYING_COOP) {
        return (Group::Playing, "Playing co-op".into(), None);
    }
    if has(ONLINE_GAME) {
        return (Group::Playing, "In game (menu)".into(), None);
    }
    if has(PLAYING_ORIGIN) {
        let t = p["playingOrigin"]["gameTitle"]
            .as_str()
            .map(|t| format!("Playing {t}"))
            .unwrap_or("Playing another game".into());
        return (Group::Playing, t, None);
    }
    if has(ONLINE_WEB) || has(ONLINE_ORIGIN) || has(ONLINE_MOBILE) || has(ONLINE_TABLET) {
        return (Group::Online, "Online".into(), None);
    }
    if has(AWAY_WEB) || has(AWAY_ORIGIN) {
        return (Group::Away, "Away".into(), None);
    }
    (Group::Offline, "Offline".into(), None)
}

fn user(u: &Value) -> Friend {
    let (group, text, join) = describe(&u["presence"]);
    Friend {
        user_id: s(&u["userId"]),
        username: s(&u["username"]),
        gravatar: s(&u["gravatarMd5"]),
        group,
        text,
        join,
    }
}

pub fn load(http: &reqwest::blocking::Client, session: &Session) -> Result<Friends, String> {
    let v: Value = http
        .get(format!("{BASE}/bf3/comcenter/initComcenter/"))
        .header("Cookie", &session.cookie)
        .header("X-Requested-With", "XMLHttpRequest")
        .send()
        .and_then(|r| r.json())
        .map_err(|e| format!("Couldn't load friends: {e}"))?;
    let ctx = &v["data"]["context"];
    if ctx.is_null() {
        return Err("Battlelog's reply has no friends list".into());
    }
    let mut friends: Vec<Friend> = ctx["friendscomcenter"]
        .as_array()
        .map(|l| l.iter().map(user).collect())
        .unwrap_or_default();
    friends.sort_by(|a, b| {
        (a.group, a.username.to_lowercase()).cmp(&(b.group, b.username.to_lowercase()))
    });
    let requests = ctx["friendrequests"]
        .as_array()
        .map(|l| {
            l.iter()
                .map(|r| {
                    user(if r["user"].is_object() {
                        &r["user"]
                    } else if r["fromUser"].is_object() {
                        &r["fromUser"]
                    } else {
                        r
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Friends { friends, requests })
}

/// accept / decline a friend request (POST /bf3/friend/<verb>/<userId>/).
pub fn act(
    http: &reqwest::blocking::Client,
    session: &Session,
    verb: &str,
    user_id: &str,
) -> Result<(), String> {
    if !["acceptFriendship", "declineFriendship", "removeFriend"].contains(&verb) {
        return Err("Unknown friend action".into());
    }
    if user_id.is_empty() || !user_id.bytes().all(|b| b.is_ascii_digit()) {
        return Err("Invalid user id".into());
    }
    let r = http
        .post(format!("{BASE}/bf3/friend/{verb}/{user_id}/"))
        .header("Cookie", &session.cookie)
        .header("X-Requested-With", "XMLHttpRequest")
        .form(&[("post-check-sum", session.checksum.as_str())])
        .send()
        .map_err(|e| e.to_string())?;
    if r.status().is_success() {
        Ok(())
    } else {
        Err(format!("Battlelog returned {}", r.status()))
    }
}

pub fn avatar_url(md5: &str) -> Option<String> {
    (md5.len() == 32 && md5.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| format!("https://secure.gravatar.com/avatar/{md5}.jpg?s=64&d=404"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn presence() {
        let (g, t, j) = super::describe(
            &json!({ "presenceStates": "264", "playingMp": { "game": 2, "platform": 1, "serverGuid": "abc-1", "serverName": "Srv", "levelName": "MP_001", "gameMode": 64, "personaId": 42 } }),
        );
        assert_eq!(g, super::Group::Playing);
        assert_eq!(t, "Srv · Grand Bazaar · Conquest Large");
        assert_eq!(j.unwrap().friend_persona, "42");
        assert_eq!(
            super::describe(&json!({ "presenceStates": 65536 })).0,
            super::Group::Away
        );
        assert_eq!(
            super::describe(&json!({ "presenceStates": "4294967297" })).0,
            super::Group::Online
        );
        assert_eq!(super::describe(&json!({})).0, super::Group::Offline);
    }
}
