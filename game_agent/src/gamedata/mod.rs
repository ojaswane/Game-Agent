use anyhow::{Context, Result, anyhow};
use std::{env, path::PathBuf};

#[derive(Debug, Clone)]
pub struct GameData {
    pub id: &'static str,
    pub name: &'static str,
    pub window_title: &'static str,
    pub executable_path: PathBuf,
}

struct GameSpec {
    id: &'static str,
    name: &'static str,
    window_title: &'static str,
    executable_env: &'static str,
}

fn game_spec(game_name: &str) -> Option<GameSpec> {
    match game_name.trim().to_ascii_lowercase().as_str() {
        "rdr2" | "rdr 2" | "red dead redemption 2" => Some(GameSpec {
            id: "rdr2",
            name: "Red Dead Redemption 2",
            window_title: "Red Dead Redemption 2",
            executable_env: "RDR2_EXECUTABLE_PATH",
        }),
        "gta5" | "gta v" | "grand theft auto v" => Some(GameSpec {
            id: "gta5",
            name: "Grand Theft Auto V",
            window_title: "Grand Theft Auto V",
            executable_env: "GTA5_EXECUTABLE_PATH",
        }),
        "spider-man 2"
        | "spiderman 2"
        | "spider-man remastered"
        | "marvel's spider-man remastered" => Some(GameSpec {
            id: "spiderman2",
            name: "Marvel's Spider-Man Remastered",
            window_title: "Marvel's Spider-Man Remastered",
            executable_env: "SPIDERMAN_2_EXECUTABLE_PATH",
        }),
        _ => None,
    }
}

pub fn resolve_game(game_name: &str) -> Result<GameData> {
    let spec = game_spec(game_name).ok_or_else(|| {
        anyhow!("Unsupported game '{game_name}'. Configure a supported game mapping in src/.env.")
    })?;
    let executable_path = env::var_os(spec.executable_env)
        .map(PathBuf::from)
        .with_context(|| {
            format!(
                "{} is not set in the environment or src/.env",
                spec.executable_env
            )
        })?;

    if !executable_path.is_file() {
        return Err(anyhow!(
            "Executable configured by {} does not exist or is not a file: {}",
            spec.executable_env,
            executable_path.display()
        ));
    }

    Ok(GameData {
        id: spec.id,
        name: spec.name,
        window_title: spec.window_title,
        executable_path,
    })
}

#[cfg(test)]
mod tests {
    use super::game_spec;

    #[test]
    fn game_names_match_configured_mappings_case_insensitively() {
        assert_eq!(
            game_spec("RDR2").unwrap().executable_env,
            "RDR2_EXECUTABLE_PATH"
        );
        assert_eq!(
            game_spec("RDR 2").unwrap().executable_env,
            "RDR2_EXECUTABLE_PATH"
        );
        assert_eq!(
            game_spec("gta v").unwrap().executable_env,
            "GTA5_EXECUTABLE_PATH"
        );
        assert_eq!(
            game_spec("Spider-Man 2").unwrap().executable_env,
            "SPIDERMAN_2_EXECUTABLE_PATH"
        );
    }
}
