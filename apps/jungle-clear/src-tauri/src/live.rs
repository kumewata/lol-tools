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

pub async fn fetch(client: &reqwest::Client) -> Result<Sample, String> {
    let body: Value = client
        .get(ALL_GAME_DATA_URL)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    parse(&body).ok_or_else(|| {
        "allgamedata is missing gameTime, currentGold, level, or the active player".into()
    })
}

pub fn parse(data: &Value) -> Option<Sample> {
    let active = &data["activePlayer"];
    let me = active["riotId"]
        .as_str()
        .or(active["summonerName"].as_str())?;
    let player = data["allPlayers"]
        .as_array()?
        .iter()
        .find(|p| p["riotId"].as_str() == Some(me) || p["summonerName"].as_str() == Some(me))?;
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
    }
}
