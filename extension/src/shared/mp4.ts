/**
 * Minimal ISO BMFF (MP4 / fMP4 / M4A) header inspector (clean-room).
 * Reads only the top-level moov box metadata (mvhd, mehd, hdlr, tkhd) using
 * small bounded range reads so the background worker can correlate ranged or
 * MSE/blob-backed media files to the hovered <video>/<audio> element.
 */

export interface Mp4HeadInfo {
  /** Total duration in seconds (0 when unknown). */
  duration: number;
  hasVideo: boolean;
  hasAudio: boolean;
  /** Maximum visual track height in pixels (0 when unknown). */
  height: number;
}

export type ByteReader = (start: number, length: number) => Promise<Uint8Array | null>;

const CHUNK_SIZE = 4096;
const MAX_READS = 6;
const VALID_BRAND_BOX = new Set(['ftyp', 'moov', 'mdat', 'free', 'skip', 'wide', 'uuid', 'styp', 'moof', 'sidx']);

function readU32(buf: Uint8Array, off: number): number {
  return ((buf[off]! << 24) >>> 0) + (buf[off + 1]! << 16) + (buf[off + 2]! << 8) + buf[off + 3]!;
}

function readU64(buf: Uint8Array, off: number): number {
  return readU32(buf, off) * 2 ** 32 + readU32(buf, off + 4);
}

function readType(buf: Uint8Array, off: number): string {
  return String.fromCharCode(buf[off]!, buf[off + 1]!, buf[off + 2]!, buf[off + 3]!);
}

/**
 * Inspect an MP4 file's header via ranged byte reads.
 * Returns null if the resource is not an ISO BMFF file or headers cannot be read within the read budget.
 */
export async function parseMp4Head(read: ByteReader, fileSize?: number): Promise<Mp4HeadInfo | null> {
  let buf: Uint8Array = new Uint8Array(0);
  let bufStart = 0;
  let reads = 0;

  const slice = async (pos: number, len: number): Promise<Uint8Array | null> => {
    if (pos < 0 || len < 0) return null;
    if (fileSize !== undefined && fileSize > 0 && pos >= fileSize) return null;
    if (pos < bufStart || pos + len > bufStart + buf.length) {
      if (reads >= MAX_READS) return null;
      reads += 1;
      const ask = Math.max(len, CHUNK_SIZE);
      const data = await read(pos, ask);
      if (!data || data.length === 0) return null;
      buf = data;
      bufStart = pos;
    }
    const rel = pos - bufStart;
    if (rel + len > buf.length) return null;
    return buf.subarray(rel, rel + len);
  };

  interface BoxHeader {
    pos: number;
    size: number;
    hdrLen: number;
    type: string;
    end: number;
  }

  const readBox = async (pos: number, limit?: number): Promise<BoxHeader | null> => {
    if (limit !== undefined && pos + 8 > limit) return null;
    const h = await slice(pos, 8);
    if (!h) return null;
    let size = readU32(h, 0);
    const type = readType(h, 4);
    let hdrLen = 8;

    if (size === 1) {
      const ext = await slice(pos + 8, 8);
      if (!ext) return null;
      size = readU64(ext, 0);
      hdrLen = 16;
    } else if (size === 0) {
      if (limit !== undefined) size = limit - pos;
      else if (fileSize !== undefined && fileSize > pos) size = fileSize - pos;
      else return null;
    }

    if (size < hdrLen) return null;
    const end = pos + size;
    if (limit !== undefined && end > limit) return null;
    return { pos, size, hdrLen, type, end };
  };

  // Validate top-level signature and locate `moov`.
  let pos = 0;
  let seenValid = false;
  let moov: BoxHeader | null = null;
  for (let i = 0; i < 16; i++) {
    const box = await readBox(pos);
    if (!box) break;
    if (!VALID_BRAND_BOX.has(box.type)) return null;
    seenValid = true;
    if (box.type === 'moov') {
      moov = box;
      break;
    }
    pos = box.end;
  }

  if (!seenValid || !moov) return null;

  let timescale = 0;
  let rawDuration = 0;
  let fragmentDuration = 0;
  let hasVideo = false;
  let hasAudio = false;
  let height = 0;

  let cur = moov.pos + moov.hdrLen;
  while (cur < moov.end) {
    const box = await readBox(cur, moov.end);
    if (!box) break;

    if (box.type === 'mvhd') {
      const payloadLen = Math.min(box.end - (box.pos + box.hdrLen), 32);
      const data = await slice(box.pos + box.hdrLen, payloadLen);
      if (data && data.length >= 20) {
        const version = data[0]!;
        if (version === 1 && data.length >= 32) {
          timescale = readU32(data, 20);
          rawDuration = readU64(data, 24);
        } else if (version === 0) {
          timescale = readU32(data, 12);
          rawDuration = readU32(data, 16);
        }
      }
    } else if (box.type === 'mvex') {
      let mc = box.pos + box.hdrLen;
      while (mc < box.end) {
        const sub = await readBox(mc, box.end);
        if (!sub) break;
        if (sub.type === 'mehd') {
          const data = await slice(sub.pos + sub.hdrLen, Math.min(sub.end - (sub.pos + sub.hdrLen), 12));
          if (data && data.length >= 8) {
            fragmentDuration = data[0] === 1 && data.length >= 12 ? readU64(data, 4) : readU32(data, 4);
          }
        }
        mc = sub.end;
      }
    } else if (box.type === 'trak') {
      let tc = box.pos + box.hdrLen;
      let trakHeight = 0;
      let trakHandler = '';
      while (tc < box.end) {
        const sub = await readBox(tc, box.end);
        if (!sub) break;
        if (sub.type === 'tkhd') {
          const bodyStart = sub.pos + sub.hdrLen;
          const bodyLen = sub.end - bodyStart;
          const data = await slice(bodyStart, Math.min(bodyLen, 96));
          if (data) {
            const version = data[0]!;
            const hOff = version === 1 ? 92 : 80;
            if (data.length >= hOff + 4) {
              // Fixed-point 16.16 pixel height.
              trakHeight = readU32(data, hOff) >>> 16;
            }
          }
        } else if (sub.type === 'mdia') {
          let md = sub.pos + sub.hdrLen;
          while (md < sub.end) {
            const msub = await readBox(md, sub.end);
            if (!msub) break;
            if (msub.type === 'hdlr') {
              const data = await slice(msub.pos + msub.hdrLen, Math.min(msub.end - (msub.pos + msub.hdrLen), 12));
              if (data && data.length >= 12) {
                trakHandler = readType(data, 8);
              }
            }
            md = msub.end;
          }
        }
        tc = sub.end;
      }
      if (trakHandler === 'vide') {
        hasVideo = true;
        if (trakHeight > height) height = trakHeight;
      } else if (trakHandler === 'soun') {
        hasAudio = true;
      }
    }

    cur = box.end;
  }

  const chosenDuration = rawDuration > 0 ? rawDuration : fragmentDuration;
  const duration = timescale > 0 && chosenDuration > 0 ? chosenDuration / timescale : 0;

  return {
    duration: Number.isFinite(duration) ? duration : 0,
    hasVideo,
    hasAudio,
    height,
  };
}

export interface PlayerHint {
  duration?: number;
  height?: number;
  isAudio?: boolean;
}

/**
 * Score how well an MP4 header matches a hovered player element.
 * Returns -1 when incompatible; higher score means closer match.
 */
export function scoreMp4Match(info: Mp4HeadInfo, player: PlayerHint): number {
  if (player.isAudio) {
    if (!info.hasAudio || info.hasVideo) return -1;
  } else if (!info.hasVideo) {
    return -1;
  }

  let score = info.hasVideo && info.hasAudio ? 40 : 10;

  if (player.duration && player.duration > 0 && info.duration > 0) {
    const diff = Math.abs(info.duration - player.duration);
    const tolerance = Math.max(1.5, player.duration * 0.03);
    if (diff > tolerance) return -1;
    score += Math.max(0, 40 - diff * 10);
  }

  if (!player.isAudio && player.height && player.height > 0 && info.height > 0) {
    if (info.height === player.height) score += 20;
    else if (Math.abs(info.height - player.height) <= 8) score += 10;
  }

  return score;
}
