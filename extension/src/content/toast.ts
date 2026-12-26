/**
 * Finished-download toast (Shadow DOM, top frame). Follows the Prism toast component shape:
 * the caller passes `{ action, onDismiss }` delegates; clicking the body runs the action,
 * the close button dismisses. The background watcher sends `downloadToast` messages.
 */
import { getLanguage, isRtl, t } from '../shared/i18n';
import { icons, prismMark } from '../shared/icons';
import { humanSize } from '../shared/media';
import { type DownloadToastMessage, TOAST_MS, type ToastAction } from '../shared/toast';
import { TOAST_CSS } from './styles';

export interface DownloadToastOptions {
  action?: ToastAction;
  onDismiss?: () => void;
}

export class DownloadToast {
  private host: HTMLElement | null = null;
  private el: HTMLElement | null = null;
  private body: HTMLElement | null = null;
  private title: HTMLElement | null = null;
  private kindIcon: HTMLElement | null = null;
  private name: HTMLElement | null = null;
  private left: HTMLElement | null = null;
  private size: HTMLElement | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private hideTimer: ReturnType<typeof setTimeout> | undefined;
  private action: ToastAction | undefined;
  private onDismiss: (() => void) | undefined;
  private visible = false;
  private readonly pending: Array<{ msg: DownloadToastMessage; options: DownloadToastOptions }> = [];

  /** Show one toast; a toast already on screen is kept, and this one follows it. */
  show(msg: DownloadToastMessage, options: DownloadToastOptions = {}): void {
    if (this.visible) {
      this.pending.push({ msg, options });
      return;
    }
    this.present(msg, options);
  }

  private present(msg: DownloadToastMessage, options: DownloadToastOptions): void {
    this.ensure();
    const el = this.el!;
    const first = msg.files[0];
    const more = Math.max(0, msg.count - Math.min(msg.files.length, 1));
    const many = msg.count > 1;
    const failed = msg.outcome === 'failed';
    this.action = options.action;
    this.onDismiss = options.onDismiss;
    this.visible = true;

    el.lang = getLanguage();
    el.dir = isRtl() ? 'rtl' : 'ltr';
    el.classList.toggle('failed', failed);
    this.kindIcon!.innerHTML = failed ? icons.alert(16) : icons.check(16);
    this.title!.textContent = many
      ? failed
        ? t('toastManyFailed', String(msg.count))
        : t('toastManyDone', String(msg.count))
      : failed
        ? t('toastFailed')
        : t('toastDone');
    this.name!.textContent = first?.fileName ?? '';
    const leftBase = failed ? first?.error || t('progressFailed') : t('toastFinished');
    this.left!.textContent = more ? `${leftBase} · ${t('toastMore', String(more))}` : leftBase;
    this.size!.textContent = first?.size ? humanSize(first.size) : '';
    const body = this.body!;
    body.setAttribute('role', this.action ? 'button' : 'group');
    if (this.action) {
      body.tabIndex = 0;
      body.title = this.action.label;
      body.setAttribute('aria-label', this.action.label);
    } else {
      body.removeAttribute('tabindex');
      body.removeAttribute('title');
      body.removeAttribute('aria-label');
    }
    const x = el.querySelector<HTMLButtonElement>('.x')!;
    x.setAttribute('aria-label', t('dismiss'));
    x.title = t('dismiss');

    if (this.hideTimer) clearTimeout(this.hideTimer);
    this.hideTimer = undefined;
    // Force a layout read so the entrance transition runs after (re)attachment.
    void el.offsetWidth;
    el.classList.add('show');
    if (this.timer) clearTimeout(this.timer);
    this.timer = setTimeout(() => this.hide(), TOAST_MS);
  }

  /** Hide the toast now (and remove its host shortly after the transition). */
  hide(): void {
    if (this.timer) clearTimeout(this.timer);
    this.timer = undefined;
    const el = this.el;
    if (!el) return;
    el.classList.remove('show');
    this.visible = false;
    this.onDismiss?.();
    this.onDismiss = undefined;
    if (this.hideTimer) clearTimeout(this.hideTimer);
    this.hideTimer = setTimeout(() => {
      this.hideTimer = undefined;
      this.host?.remove();
      this.host = null;
      this.el = null;
      this.body = null;
      this.title = null;
      this.kindIcon = null;
      this.name = null;
      this.left = null;
      this.size = null;
      this.action = undefined;
      const next = this.pending.shift();
      if (next) this.present(next.msg, next.options);
    }, 220);
  }

  private ensure(): void {
    if (this.host) return;
    const host = document.createElement('div');
    host.setAttribute('data-prism-toast', '');
    const st = host.style;
    st.setProperty('all', 'initial', 'important');
    st.setProperty('position', 'fixed', 'important');
    st.setProperty('top', '0', 'important');
    st.setProperty('left', '0', 'important');
    st.setProperty('width', '0', 'important');
    st.setProperty('height', '0', 'important');
    st.setProperty('z-index', '2147483647', 'important');
    st.setProperty('pointer-events', 'none', 'important');
    const root = host.attachShadow({ mode: 'open' });
    try {
      const sheet = new CSSStyleSheet();
      sheet.replaceSync(TOAST_CSS);
      root.adoptedStyleSheets = [sheet];
    } catch {
      const style = document.createElement('style');
      style.textContent = TOAST_CSS;
      root.append(style);
    }
    const el = document.createElement('div');
    el.className = 'toast';
    el.setAttribute('role', 'status');
    el.setAttribute('aria-live', 'polite');
    el.innerHTML = `
      <div class="head">
        ${prismMark(18)}
        <span class="title"></span>
        <span class="spacer"></span>
        <button class="x" type="button">${icons.close(13)}</button>
      </div>
      <div class="body">
        <span class="kind">${icons.check(16)}</span>
        <span class="tx">
          <span class="name"></span>
          <span class="meta"><span class="left"></span><span class="sz"></span></span>
        </span>
      </div>
      <span class="bar"><i></i></span>`;
    root.append(el);
    (document.documentElement ?? document.body).append(host);

    this.host = host;
    this.el = el;
    this.body = el.querySelector<HTMLElement>('.body');
    this.title = el.querySelector<HTMLElement>('.title');
    this.kindIcon = el.querySelector<HTMLElement>('.kind');
    this.name = el.querySelector<HTMLElement>('.name');
    this.left = el.querySelector<HTMLElement>('.left');
    this.size = el.querySelector<HTMLElement>('.sz');

    el.querySelector<HTMLButtonElement>('.x')!.addEventListener('click', (e) => {
      e.preventDefault();
      e.stopPropagation();
      if (!e.isTrusted) return;
      this.hide();
    });
    const run = (e: Event) => {
      if (!e.isTrusted || !this.action) return;
      const action = this.action;
      this.hide();
      action.run();
    };
    this.body!.addEventListener('click', run);
    this.body!.addEventListener('keydown', (e) => {
      if (e.key !== 'Enter' && e.key !== ' ') return;
      (e as KeyboardEvent).preventDefault();
      run(e);
    });
  }
}
