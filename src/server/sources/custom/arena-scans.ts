import { load } from 'cheerio';
import type { CheerioAPI } from 'cheerio';
import type { ChapterMetadata, ChapterPagesResult, MangaMetadata, MangaSource, MangaStatus, MangaType } from '../types';
import { safeFetch } from '../../services/safe-http';

const SOURCE_HOST = 'arenascan.com';
const IMAGE_HOST = 'cdn.arenascan.com';
const COVER_HOSTS = new Set([SOURCE_HOST, IMAGE_HOST]);
const PAGE_IMAGE_HOSTS = new Set([SOURCE_HOST, IMAGE_HOST]);
const USER_AGENT = 'MangaX/1.0 (+self-hosted manga library)';

const NON_CHAPTER_SLUGS = new Set([
  'manga',
  'bookmarks',
  'genre',
  'genres',
  'blog',
  'contact',
  'privacy-policy',
  'dmca',
  'wp-admin',
  'wp-login',
  'wp-json'
]);

interface TsReaderSource {
  source?: unknown;
  images?: unknown;
}

interface TsReaderPayload {
  sources?: TsReaderSource[];
  defaultSource?: unknown;
  prevUrl?: unknown;
  nextUrl?: unknown;
}

function cleanText(value: string): string {
  return value.replace(/\s+/g, ' ').trim();
}

function exactUrl(rawValue: string, baseUrl: string, allowedHosts: Set<string>): string | undefined {
  const trimmed = rawValue.trim();
  if (!trimmed || trimmed.startsWith('#') || trimmed.startsWith('data:')) return undefined;
  try {
    const url = new URL(trimmed, baseUrl);
    if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password || !allowedHosts.has(url.hostname.toLowerCase())) {
      return undefined;
    }
    url.hash = '';
    return url.href;
  } catch {
    return undefined;
  }
}

function mangaSlug(url: URL): string | undefined {
  return url.pathname.match(/^\/manga\/([a-z\d-]+)\/?$/i)?.[1];
}

function chapterUrl(rawValue: string, baseUrl: string): string | undefined {
  const resolved = exactUrl(rawValue, baseUrl, new Set([SOURCE_HOST]));
  if (!resolved) return undefined;
  try {
    const parsed = new URL(resolved);
    const match = parsed.pathname.match(/^\/([a-z\d][a-z\d-]*)\/?$/i);
    if (!match) return undefined;
    if (NON_CHAPTER_SLUGS.has(match[1].toLowerCase())) return undefined;
    return parsed.href;
  } catch {
    return undefined;
  }
}

function usefulMetadata(text: string | undefined): string | undefined {
  const value = cleanText(text || '');
  return !value || /^(?:n\/?a|unknown|updating|none|-|\?)$/i.test(value) ? undefined : value;
}

function typeValue(value: string): MangaType | undefined {
  const normalized = cleanText(value).toLowerCase();
  if (normalized === 'manga' || normalized === 'manhwa' || normalized === 'manhua' || normalized === 'webtoon') {
    return normalized;
  }
  return undefined;
}

function statusValue(value: string): MangaStatus | undefined {
  const normalized = cleanText(value).toLowerCase();
  if (normalized.includes('ongoing')) return 'ongoing';
  if (normalized.includes('completed') || normalized.includes('complete')) return 'completed';
  if (normalized.includes('hiatus')) return 'hiatus';
  return undefined;
}

function parseChapterNumber(text: string): number | null {
  const cleaned = cleanText(text);
  const direct = cleaned.match(/^(\d+(?:\.\d+)?)$/);
  if (direct) {
    const num = Number(direct[1]);
    return Number.isFinite(num) ? num : null;
  }
  const labeled = cleaned.match(/\b(?:chapter|ch\.?)\s*#?\s*(\d+(?:\.\d+)?)/i);
  if (labeled) {
    const num = Number(labeled[1]);
    return Number.isFinite(num) ? num : null;
  }
  return null;
}

function firstSrcsetUrl(srcset: string | undefined): string | undefined {
  if (!srcset) return undefined;
  return srcset.split(',').map(candidate => candidate.trim().split(/\s+/)[0]).find(Boolean);
}

function extractBalancedJsonObject(scriptText: string, marker: string): string | undefined {
  const markerIndex = scriptText.indexOf(marker);
  if (markerIndex < 0) return undefined;
  const startIndex = scriptText.indexOf('{', markerIndex + marker.length);
  if (startIndex < 0) return undefined;

  let depth = 0;
  let inString = false;
  let escaped = false;

  for (let index = startIndex; index < scriptText.length; index++) {
    const char = scriptText[index];
    if (inString) {
      if (escaped) {
        escaped = false;
      } else if (char === '\\') {
        escaped = true;
      } else if (char === '"') {
        inString = false;
      }
      continue;
    }
    if (char === '"') {
      inString = true;
    } else if (char === '{') {
      depth++;
    } else if (char === '}') {
      depth--;
      if (depth === 0) return scriptText.slice(startIndex, index + 1);
    }
  }
  return undefined;
}

function parseTsReaderPayload($: CheerioAPI): TsReaderPayload | undefined {
  for (const script of $('script').toArray()) {
    const text = $(script).html() || '';
    if (!text.includes('ts_reader.run(')) continue;
    const jsonText = extractBalancedJsonObject(text, 'ts_reader.run(');
    if (!jsonText) continue;
    try {
      const parsed = JSON.parse(jsonText);
      if (parsed && typeof parsed === 'object') return parsed as TsReaderPayload;
    } catch {
      /* Ignore malformed script blocks and continue searching. */
    }
  }
  return undefined;
}

function extractInfoFields($: CheerioAPI): Map<string, string> {
  const fields = new Map<string, string>();
  $('.imptdt').each((_, element) => {
    const $item = $(element);
    const valueNode = $item.find('a, i').first();
    const value = cleanText(valueNode.text());
    const labelClone = $item.clone();
    labelClone.find('a, i, span').remove();
    const label = cleanText(labelClone.text()).toLowerCase();
    if (label && value) fields.set(label, value);
  });
  return fields;
}

function extractImagesFromTsReader(payload: TsReaderPayload | undefined, readerUrl: string): string[] {
  if (!payload || !Array.isArray(payload.sources)) return [];
  const defaultSourceName = typeof payload.defaultSource === 'string' ? payload.defaultSource : undefined;
  const preferredSource = defaultSourceName
    ? payload.sources.find(entry => entry?.source === defaultSourceName && Array.isArray(entry.images) && entry.images.length > 0)
    : undefined;
  const activeSource = preferredSource || payload.sources.find(entry => Array.isArray(entry?.images) && entry.images.length > 0);
  if (!activeSource || !Array.isArray(activeSource.images)) return [];

  const urls: string[] = [];
  const seen = new Set<string>();
  for (const raw of activeSource.images) {
    if (typeof raw !== 'string') continue;
    const resolved = exactUrl(raw, readerUrl, PAGE_IMAGE_HOSTS);
    if (!resolved || seen.has(resolved)) continue;
    seen.add(resolved);
    urls.push(resolved);
  }
  return urls;
}

function extractImagesFromDom($: CheerioAPI, readerUrl: string): string[] {
  const collectFrom = ($doc: CheerioAPI, selector: string): string[] => {
    const urls: string[] = [];
    const seen = new Set<string>();
    $doc(selector).each((_, image) => {
      const rawUrl =
        $doc(image).attr('data-src') ||
        $doc(image).attr('data-lazy-src') ||
        $doc(image).attr('data-original') ||
        $doc(image).attr('src') ||
        firstSrcsetUrl($doc(image).attr('srcset'));
      if (!rawUrl) return;
      const resolved = exactUrl(rawUrl, readerUrl, PAGE_IMAGE_HOSTS);
      if (!resolved || seen.has(resolved)) return;
      seen.add(resolved);
      urls.push(resolved);
    });
    return urls;
  };

  const directImages = collectFrom($, '#readerarea img');
  if (directImages.length) return directImages;

  const noscriptHtml = $('#readerarea noscript').toArray().map(node => $(node).text() || $(node).html() || '').join('\n');
  if (!noscriptHtml.trim()) return [];
  return collectFrom(load(noscriptHtml), 'img');
}

function deriveChapterHeading($: CheerioAPI, readerUrl: string): { title?: string; chapterNumberText?: string } {
  const heading = cleanText($('h1.entry-title').first().text() || $('h1').first().text());
  if (heading) {
    const explicitChapter = heading.match(/\bchapter\s*#?\s*(\d+(?:\.\d+)?)/i);
    if (explicitChapter) {
      const label = `Chapter ${explicitChapter[1]}`;
      return { title: label, chapterNumberText: label };
    }
    const trailingNumber = heading.match(/(?:^|\s)(\d+(?:\.\d+)?)$/);
    if (trailingNumber) {
      const label = `Chapter ${trailingNumber[1]}`;
      return { title: label, chapterNumberText: label };
    }
    return { title: heading, chapterNumberText: heading };
  }

  try {
    const slug = new URL(readerUrl).pathname.replace(/^\/|\/$/g, '');
    const slugMatch = slug.match(/(?:-chapter-|-)?(\d+(?:-\d+)?)$/i);
    if (slugMatch) {
      const label = `Chapter ${slugMatch[1].replace('-', '.')}`;
      return { title: label, chapterNumberText: label };
    }
  } catch {
    /* Omit chapter label if the URL cannot be parsed. */
  }
  return {};
}

export class ArenaScansSource implements MangaSource {
  id = 'arena-scans';
  name = 'Arena Scans';
  baseUrl = `https://${SOURCE_HOST}`;
  domains = [SOURCE_HOST];
  allowSubdomains = false;

  canHandle(url: string): boolean {
    try {
      const parsed = new URL(url);
      return ['http:', 'https:'].includes(parsed.protocol) && !parsed.username && !parsed.password && parsed.hostname.toLowerCase() === SOURCE_HOST;
    } catch {
      return false;
    }
  }

  protected async fetchHtml(url: string): Promise<{ url: string; $: CheerioAPI }> {
    if (!this.canHandle(url)) throw new Error('Arena Scans URLs must use the exact arenascan.com host.');
    let response;
    try {
      response = await safeFetch(url, {
        allowedDomains: this.domains,
        allowSubdomains: false,
        timeoutMs: 15000,
        maxBytes: 8 * 1024 * 1024,
        headers: { Accept: 'text/html,application/xhtml+xml', 'User-Agent': USER_AGENT }
      });
    } catch (error) {
      const reason = error instanceof Error ? error.message : 'Unknown request failure.';
      throw new Error(`Arena Scans could not load the requested page: ${reason}`);
    }
    if (response.status < 200 || response.status >= 300) {
      throw new Error(`Arena Scans returned HTTP ${response.status} for ${response.url}.`);
    }
    const contentType = response.headers.get('content-type') || '';
    if (contentType && !/text\/html|application\/xhtml\+xml/i.test(contentType)) {
      throw new Error(`Arena Scans returned an unexpected content type for ${response.url}.`);
    }
    return { url: response.url, $: load(Buffer.from(response.body).toString('utf8')) };
  }

  async extractManga(url: string): Promise<MangaMetadata> {
    const { url: finalUrl, $ } = await this.fetchHtml(url);
    const slug = mangaSlug(new URL(finalUrl));
    if (!slug) throw new Error(`Arena Scans manga URLs must use /manga/{slug}/: ${finalUrl}`);

    const title = cleanText($('h1.entry-title').first().text()) || cleanText($('h1').first().text());
    if (!title) throw new Error(`Arena Scans could not find the manga title in ${finalUrl} (h1.entry-title).`);

    const canonical = $('link[rel="canonical"]').first().attr('href');
    const mainUrl = (canonical && exactUrl(canonical, finalUrl, new Set([SOURCE_HOST]))) || finalUrl;

    const thumbImg = $('.thumb img').first();
    const rawCover =
      thumbImg.attr('data-src') ||
      thumbImg.attr('data-lazy-src') ||
      thumbImg.attr('data-original') ||
      thumbImg.attr('src') ||
      $('meta[property="og:image"]').first().attr('content');
    const coverUrl = rawCover ? exactUrl(rawCover, finalUrl, COVER_HOSTS) : undefined;

    const description = usefulMetadata(
      $('.entry-content[itemprop="description"]').first().text() ||
      $('.entry-content').first().text()
    );

    const fields = extractInfoFields($);
    const author = usefulMetadata(fields.get('author'));
    const artist = usefulMetadata(fields.get('artist'));
    const status = statusValue(fields.get('status') || '');
    const type = typeValue(fields.get('type') || '');

    const rawAlternative = usefulMetadata($('.alternative').first().text());
    const altTitles = rawAlternative
      ? rawAlternative
          .split(/[,;|/\n•]+/)
          .map(cleanText)
          .filter(value => value && value.toLowerCase() !== title.toLowerCase())
      : [];

    const genres = $('.mgen a')
      .toArray()
      .map(element => cleanText($(element).text()))
      .filter(Boolean);

    return {
      title,
      mainUrl,
      externalId: slug,
      ...(coverUrl ? { coverUrl } : {}),
      ...(description ? { description } : {}),
      ...(author ? { author } : {}),
      ...(artist ? { artist } : {}),
      ...(genres.length ? { genres: [...new Set(genres)] } : {}),
      ...(altTitles.length ? { altTitles: [...new Set(altTitles)] } : {}),
      ...(status ? { status } : {}),
      ...(type ? { type } : {})
    };
  }

  async extractChapters(urlOrExternalId: string): Promise<ChapterMetadata[]> {
    let mangaUrl = urlOrExternalId.trim();
    if (!/^https?:\/\//i.test(mangaUrl)) {
      if (!/^[a-z\d-]+$/i.test(mangaUrl)) {
        throw new Error('Arena Scans chapter extraction requires a manga URL or its manga slug.');
      }
      mangaUrl = `${this.baseUrl}/manga/${mangaUrl}/`;
    }
    if (!this.canHandle(mangaUrl)) {
      throw new Error('Arena Scans chapter extraction requires a URL on arenascan.com.');
    }

    const { url: finalUrl, $ } = await this.fetchHtml(mangaUrl);
    const slug = mangaSlug(new URL(finalUrl));
    if (!slug) throw new Error(`Arena Scans did not return a /manga/{slug}/ page: ${finalUrl}`);

    const container = $('#chapterlist');
    if (!container.length) {
      throw new Error(`Arena Scans chapter list container was not found in ${finalUrl} (#chapterlist).`);
    }

    const items = container.find('li').toArray();
    if (!items.length) {
      throw new Error(`Arena Scans found no chapter entries in ${finalUrl} (#chapterlist li).`);
    }

    const chapters = new Map<string, ChapterMetadata>();
    items.forEach((item, sourcePosition) => {
      const $item = $(item);
      const link = $item.find('a[href]').first();
      const resolvedUrl = chapterUrl(link.attr('href') || '', finalUrl);
      if (!resolvedUrl || chapters.has(resolvedUrl)) return;

      const rawLabel = cleanText($item.find('.chapternum').first().text());
      const fallbackCopy = link.clone();
      fallbackCopy.find('.chapterdate').remove();
      const label = rawLabel || cleanText(fallbackCopy.text());

      const dataNum = cleanText($item.attr('data-num') || '');
      const chapterNumber = parseChapterNumber(dataNum) ?? parseChapterNumber(label);
      const displayTitle = label || (chapterNumber === null ? 'Special Chapter' : `Chapter ${chapterNumber}`);
      const releaseDate = cleanText($item.find('.chapterdate').first().text()) || undefined;

      chapters.set(resolvedUrl, {
        id: resolvedUrl,
        title: displayTitle,
        chapterNumber,
        chapterNumberText: displayTitle,
        url: resolvedUrl,
        ...(releaseDate ? { releaseDate } : {}),
        sourcePosition
      });
    });

    if (!chapters.size) {
      throw new Error(`Arena Scans chapter rows had no valid chapter URLs in ${finalUrl} (#chapterlist li a[href]).`);
    }
    return [...chapters.values()];
  }

  async extractPages(chapterUrlOrId: string): Promise<ChapterPagesResult> {
    const input = chapterUrlOrId.trim();
    if (!this.canHandle(input)) {
      throw new Error('Arena Scans reader extraction requires a chapter URL on arenascan.com.');
    }
    if (!chapterUrl(input, input)) {
      throw new Error(`Arena Scans reader URL must be a chapter page on arenascan.com: ${input}`);
    }

    const { url: readerUrl, $ } = await this.fetchHtml(input);
    const payload = parseTsReaderPayload($);
    const pageUrls = extractImagesFromTsReader(payload, readerUrl);
    const finalPages = pageUrls.length ? pageUrls : extractImagesFromDom($, readerUrl);

    if (!finalPages.length) {
      throw new Error(`Arena Scans found no reader pages at ${readerUrl} (expected ts_reader.run images or #readerarea images on ${IMAGE_HOST}).`);
    }

    const canonical = $('link[rel="canonical"]').first().attr('href');
    const chapterId =
      (canonical && chapterUrl(canonical, readerUrl)) ||
      chapterUrl(readerUrl, readerUrl) ||
      chapterUrl(input, input) ||
      readerUrl;

    const prevCandidate = typeof payload?.prevUrl === 'string' ? payload.prevUrl : $('a.ch-prev-btn').first().attr('href') || '';
    const nextCandidate = typeof payload?.nextUrl === 'string' ? payload.nextUrl : $('a.ch-next-btn').first().attr('href') || '';
    const prevChapterId = chapterUrl(prevCandidate, readerUrl);
    const nextChapterId = chapterUrl(nextCandidate, readerUrl);
    const heading = deriveChapterHeading($, readerUrl);

    return {
      chapterId,
      pages: finalPages.map((pageUrl, index) => ({ index: index + 1, url: pageUrl })),
      ...(heading.title ? { title: heading.title } : {}),
      ...(heading.chapterNumberText ? { chapterNumberText: heading.chapterNumberText } : {}),
      ...(prevChapterId ? { prevChapterId } : {}),
      ...(nextChapterId ? { nextChapterId } : {})
    };
  }
}
