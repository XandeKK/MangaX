use crate::models::{ChapterMetadata, ChapterPagesResult, MangaMetadata, PageImage};
use crate::services::sources::types::MangaSource;
use async_trait::async_trait;
use url::Url;

const SAMPLE_PAGES_SOLO_LEVELING: &[&str] = &[
    "https://images.unsplash.com/photo-1578632767115-351597cf2477?w=1200&auto=format&fit=crop&q=85",
    "https://images.unsplash.com/photo-1563089145-599997674d42?w=1200&auto=format&fit=crop&q=85",
    "https://images.unsplash.com/photo-1579783900882-c0d3dad7b119?w=1200&auto=format&fit=crop&q=85",
    "https://images.unsplash.com/photo-1618005182384-a83a8bd57fbe?w=1200&auto=format&fit=crop&q=85",
    "https://images.unsplash.com/photo-1579783902614-a3fb3927b675?w=1200&auto=format&fit=crop&q=85",
    "https://images.unsplash.com/photo-1607604276583-eef5d076aa5f?w=1200&auto=format&fit=crop&q=85",
    "https://images.unsplash.com/photo-1550684848-fac1c5b4e853?w=1200&auto=format&fit=crop&q=85",
    "https://images.unsplash.com/photo-1541701494587-cb58502866ab?w=1200&auto=format&fit=crop&q=85",
];

const SAMPLE_PAGES_FRIEREN: &[&str] = &[
    "https://images.unsplash.com/photo-1534447677768-be436bb09401?w=1200&auto=format&fit=crop&q=85",
    "https://images.unsplash.com/photo-1518709268805-4e9042af9f23?w=1200&auto=format&fit=crop&q=85",
    "https://images.unsplash.com/photo-1509198397868-475647b2a1e5?w=1200&auto=format&fit=crop&q=85",
    "https://images.unsplash.com/photo-1518709414768-a88981a4515d?w=1200&auto=format&fit=crop&q=85",
    "https://images.unsplash.com/photo-1451187580459-43490279c0fa?w=1200&auto=format&fit=crop&q=85",
    "https://images.unsplash.com/photo-1519681393784-d120267933ba?w=1200&auto=format&fit=crop&q=85",
];

pub struct SampleMangaSource;

#[async_trait]
impl MangaSource for SampleMangaSource {
    fn id(&self) -> &'static str {
        "sample-local"
    }

    fn name(&self) -> &'static str {
        "MangaX Sample & Offline Archive"
    }

    fn base_url(&self) -> &'static str {
        "https://frank.local"
    }

    fn domains(&self) -> Vec<String> {
        vec!["frank.local".to_string()]
    }

    fn can_handle(&self, url: &str) -> bool {
        Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(|h| h.eq_ignore_ascii_case("frank.local")))
            .unwrap_or(false)
    }

    async fn extract_manga(&self, url: &str) -> Result<MangaMetadata, String> {
        if url.contains("frieren") {
            return Ok(MangaMetadata {
                id: None,
                title: "Sousou no Frieren (Frieren: Beyond Journey's End)".to_string(),
                alt_titles: None,
                description: Some("A maga elfa Frieren e seus corajosos companheiros derrotaram o Rei Demônio e trouxeram paz à terra. Para os elfos imortais, uma década é um piscar de olhos; Frieren embarca em uma nova jornada para compreender a efemeridade humana.".to_string()),
                cover_url: Some("https://images.unsplash.com/photo-1534447677768-be436bb09401?w=600&auto=format&fit=crop&q=80".to_string()),
                manga_type: Some("manga".to_string()),
                status: Some("ongoing".to_string()),
                author: Some("Yamada Kanehito".to_string()),
                artist: Some("Abe Tsukasa".to_string()),
                main_url: url.to_string(),
                external_id: None,
                genres: Some(vec!["Aventura".into(), "Fantasia".into(), "Drama".into(), "Slice of Life".into()]),
                warnings: None,
            });
        }

        Ok(MangaMetadata {
            id: None,
            title: "Solo Leveling (Only I Level Up)".to_string(),
            alt_titles: None,
            description: Some("Em um mundo onde caçadores despertam com poderes mágicos, Sung Jin-woo é conhecido como o caçador mais fraco da humanidade. Após uma expedição quase fatal, ele acorda em um hospital com uma interface misteriosa que só ele pode ver.".to_string()),
            cover_url: Some("https://images.unsplash.com/photo-1578632767115-351597cf2477?w=600&auto=format&fit=crop&q=80".to_string()),
            manga_type: Some("manhwa".to_string()),
            status: Some("completed".to_string()),
            author: Some("Chugong".to_string()),
            artist: Some("DUBU (REDICE Studio)".to_string()),
            main_url: url.to_string(),
            external_id: None,
            genres: Some(vec!["Ação".into(), "Fantasia".into(), "Sobrenatural".into(), "RPG".into()]),
            warnings: None,
        })
    }

    async fn extract_chapters(&self, url_or_external_id: &str) -> Result<Vec<ChapterMetadata>, String> {
        if url_or_external_id.contains("frieren") {
            return Ok(vec![
                ChapterMetadata {
                    id: "fr-ch-01".into(),
                    manga_id: None,
                    source_id: None,
                    title: "Capítulo 1: O Fim da Aventura".into(),
                    chapter_number: Some(1.0),
                    chapter_number_text: "Capítulo 1".into(),
                    volume: None,
                    url: "https://frank.local/read/fr-ch-01".into(),
                    release_date: Some("2024-02-10".into()),
                    language: None,
                    pages_count: Some(SAMPLE_PAGES_FRIEREN.len() as i64),
                    subtitle: None,
                    source_position: Some(0),
                    warnings: None,
                },
                ChapterMetadata {
                    id: "fr-ch-02".into(),
                    manga_id: None,
                    source_id: None,
                    title: "Capítulo 2: A Mentira do Mago".into(),
                    chapter_number: Some(2.0),
                    chapter_number_text: "Capítulo 2".into(),
                    volume: None,
                    url: "https://frank.local/read/fr-ch-02".into(),
                    release_date: Some("2024-02-17".into()),
                    language: None,
                    pages_count: Some(SAMPLE_PAGES_FRIEREN.len() as i64),
                    subtitle: None,
                    source_position: Some(1),
                    warnings: None,
                },
                ChapterMetadata {
                    id: "fr-ch-03".into(),
                    manga_id: None,
                    source_id: None,
                    title: "Capítulo 3: Flores Lunares Azuis".into(),
                    chapter_number: Some(3.0),
                    chapter_number_text: "Capítulo 3".into(),
                    volume: None,
                    url: "https://frank.local/read/fr-ch-03".into(),
                    release_date: Some("2024-02-24".into()),
                    language: None,
                    pages_count: Some(SAMPLE_PAGES_FRIEREN.len() as i64),
                    subtitle: None,
                    source_position: Some(2),
                    warnings: None,
                },
            ]);
        }

        Ok(vec![
            ChapterMetadata {
                id: "sl-ch-01".into(),
                manga_id: None,
                source_id: None,
                title: "Capítulo 1: O Caçador Mais Fraco".into(),
                chapter_number: Some(1.0),
                chapter_number_text: "Capítulo 1".into(),
                volume: None,
                url: "https://frank.local/read/sl-ch-01".into(),
                release_date: Some("2024-01-10".into()),
                language: None,
                pages_count: Some(SAMPLE_PAGES_SOLO_LEVELING.len() as i64),
                subtitle: None,
                source_position: Some(0),
                warnings: None,
            },
            ChapterMetadata {
                id: "sl-ch-02".into(),
                manga_id: None,
                source_id: None,
                title: "Capítulo 2: O Covil Duplo".into(),
                chapter_number: Some(2.0),
                chapter_number_text: "Capítulo 2".into(),
                volume: None,
                url: "https://frank.local/read/sl-ch-02".into(),
                release_date: Some("2024-01-17".into()),
                language: None,
                pages_count: Some(SAMPLE_PAGES_SOLO_LEVELING.len() as i64),
                subtitle: None,
                source_position: Some(1),
                warnings: None,
            },
            ChapterMetadata {
                id: "sl-ch-03".into(),
                manga_id: None,
                source_id: None,
                title: "Capítulo 3: Os Mandamentos da Estátua".into(),
                chapter_number: Some(3.0),
                chapter_number_text: "Capítulo 3".into(),
                volume: None,
                url: "https://frank.local/read/sl-ch-03".into(),
                release_date: Some("2024-01-24".into()),
                language: None,
                pages_count: Some(SAMPLE_PAGES_SOLO_LEVELING.len() as i64),
                subtitle: None,
                source_position: Some(2),
                warnings: None,
            },
            ChapterMetadata {
                id: "sl-ch-04".into(),
                manga_id: None,
                source_id: None,
                title: "Capítulo 4: Despertar Secreto".into(),
                chapter_number: Some(4.0),
                chapter_number_text: "Capítulo 4".into(),
                volume: None,
                url: "https://frank.local/read/sl-ch-04".into(),
                release_date: Some("2024-01-31".into()),
                language: None,
                pages_count: Some(SAMPLE_PAGES_SOLO_LEVELING.len() as i64),
                subtitle: None,
                source_position: Some(3),
                warnings: None,
            },
        ])
    }

    async fn extract_pages(&self, chapter_url_or_id: &str) -> Result<ChapterPagesResult, String> {
        let is_frieren = chapter_url_or_id.contains("fr-");
        let list = if is_frieren {
            SAMPLE_PAGES_FRIEREN
        } else {
            SAMPLE_PAGES_SOLO_LEVELING
        };
        Ok(ChapterPagesResult {
            chapter_id: chapter_url_or_id.to_string(),
            title: Some(if is_frieren { "Sousou no Frieren" } else { "Solo Leveling" }.into()),
            chapter_number_text: None,
            next_chapter_id: None,
            prev_chapter_id: None,
            warnings: None,
            pages: list
                .iter()
                .enumerate()
                .map(|(i, url)| PageImage {
                    index: i + 1,
                    url: (*url).to_string(),
                    width: Some(1200),
                    height: Some(1800),
                })
                .collect(),
        })
    }
}
