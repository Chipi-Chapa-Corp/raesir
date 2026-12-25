use crate::{catalog, model::LibraryGame};

pub fn page_url(game: &LibraryGame) -> String {
    let steam_appid = game.metadata_steam_appid.or_else(|| {
        (game.store == "steam")
            .then(|| game.id.parse::<u32>().ok())
            .flatten()
    });
    match steam_appid {
        Some(appid) => format!("https://www.pcgamingwiki.com/api/appid.php?appid={appid}"),
        None => format!(
            "https://www.pcgamingwiki.com/w/index.php?search={}",
            catalog::encode(&game.title)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::page_url;
    use crate::catalog;

    #[test]
    fn links_steam_games_by_appid_and_searches_for_the_rest() {
        let steam = catalog::entry("steam", "990080", "Hogwarts Legacy", vec![], "test");
        assert_eq!(
            page_url(&steam),
            "https://www.pcgamingwiki.com/api/appid.php?appid=990080"
        );

        let mut xbox = catalog::entry("xbox", "9NZV0DZQP4QM", "Split Fiction", vec![], "test");
        assert_eq!(
            page_url(&xbox),
            "https://www.pcgamingwiki.com/w/index.php?search=Split%20Fiction"
        );

        xbox.metadata_steam_appid = Some(2001120);
        assert_eq!(
            page_url(&xbox),
            "https://www.pcgamingwiki.com/api/appid.php?appid=2001120"
        );
    }
}
