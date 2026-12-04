import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { load } from 'cheerio';
import type { CheerioAPI } from 'cheerio';
import { getSourceForUrl } from '../src/server/sources';
import { ArenaScansSource } from '../src/server/sources/custom/arena-scans';

const mangaFixture = readFileSync(path.join(process.cwd(), 'tests/fixtures/arena-manga.html'), 'utf8');
const readerFixture = readFileSync(path.join(process.cwd(), 'tests/fixtures/arena-reader-165.html'), 'utf8');
const mangaUrl = 'https://arenascan.com/manga/clever-cleaning-life-of-the-returned-genius-hunter/';
const chapter165Url = 'https://arenascan.com/clever-cleaning-life-of-the-returned-genius-hunter-chapter-165/';

class FixtureArenaScansSource extends ArenaScansSource {
  constructor(private readonly readerHtml = readerFixture, private readonly mangaHtml = mangaFixture) {
    super();
  }

  async fetchHtml(url: string): Promise<{ url: string; $: CheerioAPI }> {
    if (url.includes('/manga/')) return { url: mangaUrl, $: load(this.mangaHtml) };
    return { url, $: load(this.readerHtml) };
  }
}

const source = new FixtureArenaScansSource();
assert.equal(getSourceForUrl(mangaUrl).id, 'arena-scans');
assert.equal(source.canHandle(mangaUrl), true);
assert.equal(source.canHandle(chapter165Url), true);
assert.equal(source.canHandle('https://www.arenascan.com/manga/clever-cleaning-life-of-the-returned-genius-hunter/'), false);
assert.throws(() => getSourceForUrl('https://cdn.arenascan.com/arena-bucket/258702/165/297afbb53897.webp'), /No TypeScript source adapter supports/);
assert.throws(() => getSourceForUrl('https://sub.arenascan.com/manga/example/'), /No TypeScript source adapter supports/);

const metadata = await source.extractManga(mangaUrl);
assert.equal(metadata.title, 'Clever Cleaning Life Of The Returned Genius Hunter');
assert.equal(metadata.mainUrl, mangaUrl);
assert.equal(metadata.externalId, 'clever-cleaning-life-of-the-returned-genius-hunter');
assert.equal(metadata.coverUrl, 'https://arenascan.com/wp-content/uploads/2025/08/42238b40-62fe-40cd-ab56-ba21e6e1f9b7.jpg');
assert.equal(metadata.description, 'Kim Jun-Woo returns ten years into the past and must work as a Dungeon Cleaner to unseal his skills.');
assert.equal(metadata.author, undefined, 'placeholder author values like n/a are omitted');
assert.equal(metadata.artist, 'Studio Clean');
assert.equal(metadata.status, 'ongoing');
assert.equal(metadata.type, 'manhwa');
assert.deepEqual(metadata.genres, ['Action', 'Adventure', 'Fantasy']);
assert.deepEqual(metadata.altTitles, [
  'The Dungeon Cleaning Life of a Once Genius Hunter',
  '회귀한 천재 헌터의 슬기로운 청소생활'
]);

const relativeCoverMetadata = await new FixtureArenaScansSource(
  readerFixture,
  mangaFixture
    .replaceAll('https://arenascan.com/wp-content/uploads/2025/08/42238b40-62fe-40cd-ab56-ba21e6e1f9b7.jpg', '/wp-content/uploads/local-cover.jpg')
    .replace('Author <i>n/a</i>', 'Author <i>Han Writer</i>')
).extractManga(mangaUrl);
assert.equal(relativeCoverMetadata.coverUrl, 'https://arenascan.com/wp-content/uploads/local-cover.jpg');
assert.equal(relativeCoverMetadata.author, 'Han Writer');

const chapters = await source.extractChapters(mangaUrl);
assert.equal(chapters.length, 4, 'duplicate chapter URLs are deduplicated');
assert.deepEqual(chapters.map(chapter => chapter.chapterNumber), [165, 44.5, 1, null]);
assert.equal(chapters[0].url, chapter165Url);
assert.equal(chapters[0].title, 'Chapter 165');
assert.equal(chapters[0].releaseDate, 'October 28, 2026');
assert.equal(chapters[1].url, 'https://arenascan.com/clever-cleaning-life-of-the-returned-genius-hunter-44-5/', 'relative chapter links resolve against the manga page');
assert.equal(chapters[2].url, 'https://arenascan.com/clever-cleaning-life-of-the-returned-genius-hunter-1/');
assert.equal(chapters[3].title, 'Prologue');
assert.equal(chapters[3].chapterNumber, null, 'non-numeric special chapters preserve null chapterNumber');

const chaptersBySlug = await source.extractChapters('clever-cleaning-life-of-the-returned-genius-hunter');
assert.equal(chaptersBySlug.length, 4);

await assert.rejects(
  new FixtureArenaScansSource(readerFixture, '<html><body><h1>No list</h1></body></html>').extractChapters(mangaUrl),
  /chapter list container was not found/
);

const reader = await source.extractPages(chapter165Url);
assert.equal(reader.chapterId, chapter165Url);
assert.equal(reader.title, 'Chapter 165');
assert.equal(reader.chapterNumberText, 'Chapter 165');
assert.equal(reader.prevChapterId, 'https://arenascan.com/clever-cleaning-life-of-the-returned-genius-hunter-chapter-164/');
assert.equal(reader.nextChapterId, 'https://arenascan.com/clever-cleaning-life-of-the-returned-genius-hunter-chapter-166/');
assert.equal(reader.pages.length, 3, 'selects defaultSource, filters non-allowlisted hosts, and deduplicates images');
assert.deepEqual(reader.pages, [
  { index: 1, url: 'https://cdn.arenascan.com/arena-bucket/258702/165/297afbb53897.webp' },
  { index: 2, url: 'https://cdn.arenascan.com/arena-bucket/258702/165/e374a3132717.webp' },
  { index: 3, url: 'https://cdn.arenascan.com/arena-bucket/258702/165/d9c393976a51.webp' }
]);

const noscriptOnlyHtml = readerFixture.replace(/<script>[\s\S]*?<\/script>/, '');
const noscriptReader = await new FixtureArenaScansSource(noscriptOnlyHtml).extractPages(chapter165Url);
assert.equal(noscriptReader.pages.length, 2, 'falls back to #readerarea noscript images when ts_reader.run is absent');
assert.equal(noscriptReader.prevChapterId, undefined, 'hash placeholder navigation links are ignored');

const relativeImageHtml = readerFixture.replace(
  'https:\\/\\/cdn.arenascan.com\\/arena-bucket\\/258702\\/165\\/297afbb53897.webp',
  '\\/uploads\\/chapters\\/165\\/001.webp'
);
const relativeReader = await new FixtureArenaScansSource(relativeImageHtml).extractPages(chapter165Url);
assert.equal(relativeReader.pages[0].url, 'https://arenascan.com/uploads/chapters/165/001.webp');

await assert.rejects(
  new FixtureArenaScansSource('<html><body><div id="readerarea"></div></body></html>').extractPages(chapter165Url),
  /found no reader pages/
);
await assert.rejects(
  source.extractPages(mangaUrl),
  /reader URL must be a chapter page/
);
await assert.rejects(
  source.extractPages('https://sub.arenascan.com/clever-cleaning-life-of-the-returned-genius-hunter-chapter-165/'),
  /requires a chapter URL on arenascan.com/
);

console.log('[PASS] Arena Scans exact-host routing, metadata, chapter extraction, and ts_reader/noscript reader pages');
