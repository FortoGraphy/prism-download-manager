// Prism on a server: "Create your account" the first time, "Sign in" after that
// (crates/prism-server/src/auth.rs). Shown instead of the main window until signed in.

import { type FormEvent, useEffect, useRef, useState } from "react";
import { Checkbox } from "../components/Controls";
import { BrandTile } from "../components/LogoMark";
import { Icon } from "../design/icons";
import type { IconName } from "../design/icons/names";
import { t } from "../lib/i18n";
import { createAccount, signIn } from "../lib/server";

/** The page's colours before the settings are there: the theme last used here, else the system's. */
export function applySignInTheme() {
  let theme: string | null = null;
  try {
    theme = localStorage.getItem("prism.theme");
  } catch {
    /* storage unavailable */
  }
  if (theme !== "light" && theme !== "dark") theme = window.matchMedia?.("(prefers-color-scheme: light)").matches ? "light" : "dark";
  document.documentElement.dataset.theme = theme;
}

/** What the server's code means (auth.rs `AuthError::code`), in words. */
export function authMessage(code: unknown): string {
  const c = String(code);
  if (c.startsWith("auth:wait:")) return t("Too many tries. Try again in {seconds} s.", { seconds: c.slice(10) });
  switch (c) {
    case "auth:wrong":
      return t("The name or password is wrong.");
    case "auth:code":
      return t("The setup code is wrong.");
    case "auth:taken":
      return t("The account already exists. Sign in with it.");
    case "auth:short":
      return t("The password needs at least 8 characters.");
    case "auth:name":
      return t("Enter a user name.");
    case "network":
      return t("Prism's server can't be reached.");
    default:
      return c;
  }
}

function Field({
  icon,
  label,
  value,
  onChange,
  type = "text",
  autoComplete,
  autoFocus,
  mono,
  invalid,
}: {
  icon: IconName;
  label: string;
  value: string;
  onChange: (v: string) => void;
  type?: "text" | "password";
  autoComplete: string;
  autoFocus?: boolean;
  mono?: boolean;
  invalid?: boolean;
}) {
  const [shown, setShown] = useState(false);
  const password = type === "password";
  return (
    <label className="field">
      <span className="field__label">{label}</span>
      <span className={`input input--lg${invalid ? " input--invalid" : ""}`}>
        <Icon name={icon} size={16} />
        <input
          type={password && !shown ? "password" : "text"}
          value={value}
          onChange={(e) => onChange(e.target.value)}
          autoComplete={autoComplete}
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          autoFocus={autoFocus}
          className={mono ? "t-mono" : undefined}
          name={autoComplete}
        />
        {password && (
          <button type="button" className="auth__eye" aria-label={shown ? t("Hide password") : t("Show password")} aria-pressed={shown} onClick={() => setShown(!shown)}>
            <Icon name="eye" size={16} />
          </button>
        )}
      </span>
    </label>
  );
}

export function AuthScreen({ setup, version, onDone }: { setup: boolean; version?: string; onDone: () => void }) {
  const [creating, setCreating] = useState(setup);
  const [user, setUser] = useState("");
  const [password, setPassword] = useState("");
  const [repeat, setRepeat] = useState("");
  const [code, setCode] = useState("");
  const [remember, setRemember] = useState(true);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const form = useRef<HTMLFormElement>(null);

  useEffect(() => {
    applySignInTheme();
    document.documentElement.dataset.window = "auth";
  }, []);

  const mismatch = creating && repeat !== "" && repeat !== password;
  const ready = user.trim() !== "" && password !== "" && (!creating || (repeat !== "" && code.trim() !== ""));

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!ready || busy) return;
    if (mismatch) return setError(t("The passwords don't match."));
    setBusy(true);
    setError("");
    try {
      if (creating) await createAccount(user.trim(), password, code, remember);
      else await signIn(user.trim(), password, remember);
      onDone();
    } catch (err) {
      // Someone made the account meanwhile: sign in with it.
      if (err === "auth:taken") setCreating(false);
      setError(authMessage(err));
      setBusy(false);
    }
  };

  return (
    <div className="auth canvas">
      <form ref={form} className="auth__card glass-strong" onSubmit={(e) => void submit(e)} noValidate>
        <div className="auth__head">
          <BrandTile size={56} />
          <h1>{creating ? t("Welcome to Prism") : t("Sign in to Prism")}</h1>
          <p>{creating ? t("Create the account you will sign in with. Prism keeps it on this server.") : t("Sign in to see and manage your downloads.")}</p>
        </div>
        <Field icon="user" label={t("User name")} value={user} onChange={setUser} autoComplete="username" autoFocus />
        <Field icon="key" label={creating ? t("New password") : t("Password")} value={password} onChange={setPassword} type="password" autoComplete={creating ? "new-password" : "current-password"} />
        {creating && (
          <>
            <Field icon="key" label={t("Repeat the password")} value={repeat} onChange={setRepeat} type="password" autoComplete="new-password" invalid={mismatch} />
            <div className="field">
              <Field icon="lock-closed" label={t("Setup code")} value={code} onChange={setCode} autoComplete="one-time-code" mono />
              <span className="field__hint">{t("It's in Prism's log on the server, for example: docker logs prism")}</span>
            </div>
          </>
        )}
        <Checkbox checked={remember} onChange={setRemember}>
          {t("Stay signed in")}
        </Checkbox>
        <p className="auth__error" role="alert">
          {error || (mismatch ? t("The passwords don't match.") : "")}
        </p>
        <button type="submit" className="btn btn--primary btn--lg auth__submit" disabled={!ready || busy}>
          {busy ? t("Signing in…") : creating ? t("Create account") : t("Sign in")}
        </button>
      </form>
      {version && <p className="auth__foot">Prism {version}</p>}
    </div>
  );
}
