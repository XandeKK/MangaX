use crate::models::{ChapterMetadata, ChapterPagesResult, MangaMetadata};
use async_trait::async_trait;

#[async_trait]
pub trait MangaSource: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn base_url(&self) -> &'static str;
    fn domains(&self) -> Vec<String>;
    fn allow_subdomains(&self) -> bool {
        false
    }
    fn can_handle(&self, url: &str) -> bool;
    async fn extract_manga(&self, url: &str) -> Result<MangaMetadata, String>;
    async fn extract_chapters(&self, url_or_external_id: &str) -> Result<Vec<ChapterMetadata>, String>;
    async fn extract_pages(&self, chapter_url_or_id: &str) -> Result<ChapterPagesResult, String>;
}
