//! Reads the Riot Live Client Data API that the game serves on localhost.

use std::time::Duration;

use serde_json::Value;

use crate::tracker::{Health, Sample};

pub const ALL_GAME_DATA_URL: &str = "https://127.0.0.1:2999/liveclientdata/allgamedata";

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        // The game uses a self-signed certificate, and the URL is fixed to localhost.
        .danger_accept_invalid_certs(true)
        .timeout(Duration::from_secs(1))
        .build()
        .expect("TLS backend is available")
}

/// `gameData.gameMode` of the practice tool, the only mode the app records.
pub const PRACTICE_TOOL: &str = "PRACTICETOOL";

/// What one poll found.
#[derive(Debug, PartialEq)]
pub enum Reading {
    /// A practice tool game: the sample the tracker reads and the champion being played.
    Practice {
        sample: Sample,
        champion: Option<String>,
    },
    /// Any other game. Nothing of it is read or recorded; the mode ("CLASSIC",
    /// or "" when the payload has none) is only shown.
    OtherMode(String),
}

/// One poll.
pub async fn fetch(client: &reqwest::Client) -> Result<Reading, String> {
    let body: Value = client
        .get(ALL_GAME_DATA_URL)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    read(&body)
}

/// Sorts a payload by game mode before reading anything else from it.
/// The loading screen's error payload is an error, as before.
pub fn read(data: &Value) -> Result<Reading, String> {
    if data.get("errorCode").is_some() {
        return Err("the game is not ready (allgamedata returned an error)".to_string());
    }
    match data["gameData"]["gameMode"].as_str() {
        Some(PRACTICE_TOOL) => {}
        mode => return Ok(Reading::OtherMode(mode.unwrap_or_default().to_string())),
    }
    let sample = parse(data).ok_or_else(|| {
        "allgamedata is missing gameTime, currentGold, level, or the active player".to_string()
    })?;
    Ok(Reading::Practice {
        sample,
        champion: champion(data),
    })
}

/// The active player's entry in `allPlayers`, matched by Riot ID (or the
/// summoner name older clients give).
fn active_player(data: &Value) -> Option<&Value> {
    let active = &data["activePlayer"];
    let me = active["riotId"]
        .as_str()
        .or(active["summonerName"].as_str())?;
    data["allPlayers"]
        .as_array()?
        .iter()
        .find(|p| p["riotId"].as_str() == Some(me) || p["summonerName"].as_str() == Some(me))
}

/// Prefix of `rawChampionName` before the champion's id.
const RAW_CHAMPION_PREFIX: &str = "game_character_displayname_";

/// The active player's champion as its id ("Talon"): `rawChampionName`
/// without its prefix, which does not change with the client's language,
/// else `championName`.
pub fn champion(data: &Value) -> Option<String> {
    let player = active_player(data)?;
    let raw = player["rawChampionName"]
        .as_str()
        .and_then(|r| r.strip_prefix(RAW_CHAMPION_PREFIX));
    raw.or(player["championName"].as_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

pub fn parse(data: &Value) -> Option<Sample> {
    let active = &data["activePlayer"];
    let player = active_player(data)?;
    let stats = &active["championStats"];
    // Optional: without health the tracker still times kills, just not hits.
    let health = stats["currentHealth"]
        .as_f64()
        .zip(stats["maxHealth"].as_f64())
        .map(|(current, max)| Health { current, max });
    Some(Sample {
        game_time: data["gameData"]["gameTime"].as_f64()?,
        gold: active["currentGold"].as_f64()?,
        level: u32::try_from(active["level"].as_u64()?).ok()?,
        creep_score: u32::try_from(player["scores"]["creepScore"].as_u64()?).ok()?,
        health,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_active_player() {
        let data = json!({
            "activePlayer": {
                "riotId": "Me#JP1",
                "currentGold": 590.5,
                "level": 2,
                "championStats": {"currentHealth": 612.25, "maxHealth": 801.5}
            },
            "allPlayers": [
                {"riotId": "Other#JP1", "scores": {"creepScore": 30}},
                {"riotId": "Me#JP1", "scores": {"creepScore": 4}}
            ],
            "gameData": {"gameTime": 101.25, "gameMode": "PRACTICETOOL"}
        });
        assert_eq!(
            parse(&data),
            Some(Sample {
                game_time: 101.25,
                gold: 590.5,
                level: 2,
                creep_score: 4,
                health: Some(Health {
                    current: 612.25,
                    max: 801.5
                }),
            })
        );
    }

    #[test]
    fn champion_is_the_raw_id_of_the_active_player() {
        let data = json!({
            "activePlayer": {"riotId": "Me#JP1"},
            "allPlayers": [
                {"riotId": "Other#JP1", "championName": "Annie",
                 "rawChampionName": "game_character_displayname_Annie"},
                {"riotId": "Me#JP1", "championName": "タロン",
                 "rawChampionName": "game_character_displayname_Talon"}
            ]
        });
        assert_eq!(champion(&data).as_deref(), Some("Talon"));
    }

    #[test]
    fn champion_falls_back_to_the_display_name_or_none() {
        let data = json!({
            "activePlayer": {"summonerName": "Me"},
            "allPlayers": [{"summonerName": "Me", "championName": "Talon"}]
        });
        assert_eq!(champion(&data).as_deref(), Some("Talon"));
        let data = json!({
            "activePlayer": {"summonerName": "Me"},
            "allPlayers": [{"summonerName": "Me", "championName": " "}]
        });
        assert_eq!(champion(&data), None);
        assert_eq!(champion(&json!({"errorCode": "RESOURCE_NOT_FOUND"})), None);
    }

    #[test]
    fn missing_health_still_parses() {
        let data = json!({
            "activePlayer": {"summonerName": "Me", "currentGold": 500.0, "level": 1},
            "allPlayers": [{"summonerName": "Me", "scores": {"creepScore": 0}}],
            "gameData": {"gameTime": 3.0}
        });
        assert_eq!(parse(&data).map(|s| s.health), Some(None));
    }

    #[test]
    fn loading_screen_payload_is_none() {
        assert_eq!(parse(&json!({"errorCode": "RESOURCE_NOT_FOUND"})), None);
        assert!(read(&json!({"errorCode": "RESOURCE_NOT_FOUND"})).is_err());
    }

    fn game(mode: Option<&str>) -> Value {
        let mut data = json!({
            "activePlayer": {"riotId": "Me#JP1", "currentGold": 500.0, "level": 1},
            "allPlayers": [{"riotId": "Me#JP1", "championName": "Talon",
                            "scores": {"creepScore": 0}}],
            "gameData": {"gameTime": 3.0}
        });
        if let Some(mode) = mode {
            data["gameData"]["gameMode"] = json!(mode);
        }
        data
    }

    #[test]
    fn practice_tool_is_read() {
        let Ok(Reading::Practice { sample, champion }) = read(&game(Some("PRACTICETOOL"))) else {
            panic!("practice tool is not read");
        };
        assert_eq!(sample.game_time, 3.0);
        assert_eq!(champion.as_deref(), Some("Talon"));
    }

    #[test]
    fn other_modes_are_not_read() {
        for mode in ["CLASSIC", "ARAM", "TUTORIAL_MODULE_1", "practicetool"] {
            assert_eq!(
                read(&game(Some(mode))),
                Ok(Reading::OtherMode(mode.to_string())),
                "{mode}"
            );
        }
        // A payload without a mode is not taken for the practice tool.
        assert_eq!(read(&game(None)), Ok(Reading::OtherMode(String::new())));
    }

    #[test]
    fn other_modes_are_skipped_even_when_unparseable() {
        let data = json!({"gameData": {"gameMode": "CLASSIC"}});
        assert_eq!(read(&data), Ok(Reading::OtherMode("CLASSIC".to_string())));
    }
}
