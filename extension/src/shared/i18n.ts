import english from '../../static/_locales/en/messages.json';
import { api } from './api';

type Message = keyof typeof english;

export function t(key: Message, substitutions?: string | string[]): string {
  const localized = api?.i18n?.getMessage(key, substitutions);
  if (localized) return localized;
  const values = typeof substitutions === 'string' ? [substitutions] : substitutions ?? [];
  return english[key].message.replace(/\$value(\d+)\$/g, (_, index: string) => values[Number(index) - 1] ?? '');
}

export function setDocumentLanguage(): void {
  const language = api.i18n.getUILanguage().split(/[-_]/)[0]?.toLowerCase();
  document.documentElement.lang = language === 'ja' || language === 'bn' ? language : 'en';
}

export function localizeDocument(): void {
  setDocumentLanguage();
  for (const element of document.querySelectorAll<HTMLElement>('[data-i18n]')) {
    const key = element.dataset.i18n as Message;
    const markup = Array.from(element.children);
    if (!markup.length) {
      element.textContent = t(key);
      continue;
    }
    // Reinsert the existing <code> examples in the order specified by the translation.
    const tokens = markup.map((_, index) => `{code${index}}`);
    const parts = t(key, tokens).split(/(\{code\d+\})/);
    element.replaceChildren(...parts.map((part) => {
      const index = tokens.indexOf(part);
      return index === -1 ? part : markup[index]!.cloneNode(true);
    }));
  }
}
