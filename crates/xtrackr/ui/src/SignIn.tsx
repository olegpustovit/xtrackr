"use no memo" // Forms re-render rarely; skipping the compiler keeps the bundle in budget.
import { useState } from "react"
import { api, message, type Config } from "./api"
import { oidcError } from "./App"
import { useRoute } from "./route"
import { Field } from "./ui"

export function SignIn({ config, onDone }: { config: Config; onDone: () => void }) {
  const { params } = useRoute()
  const [mode, setMode] = useState<"in" | "up">("in")
  const [error, setError] = useState("")
  const [busy, setBusy] = useState(false)
  const callbackError = params.get("error")
  const up = mode === "up" && config.signup

  async function submit(e: React.FormEvent<HTMLFormElement>) {
    e.preventDefault()
    const f = Object.fromEntries(new FormData(e.currentTarget))
    setBusy(true)
    setError("")
    try {
      await api(up ? "/api/auth/signup" : "/api/auth/login", "POST", f)
      // Keep the requested page, minus the OIDC error.
      const q = new URLSearchParams(location.search)
      q.delete("error")
      history.replaceState(null, "", location.pathname + (q.size ? `?${q}` : ""))
      onDone()
    } catch (err) {
      setError(message(err))
      setBusy(false)
    }
  }

  const toggle = () => {
    setMode(up ? "in" : "up")
    setError("")
  }

  return (
    <main className="auth">
      <div className="auth-box">
        <div className="brand">xtrackr</div>
        <div className="auth-head">
          <h1>{up ? "Create your account" : "Sign in"}</h1>
          <p className="muted">{up ? "You get a workspace to add your first site to." : "Welcome back. Sign in with your email."}</p>
        </div>
        {callbackError && !error && (
          <p className="banner" role="alert">
            {oidcError(callbackError, config)}
          </p>
        )}
        <form className="form" onSubmit={submit}>
          <Field label="Email">
            <input name="email" type="email" autoComplete={up ? "email" : "username"} spellCheck={false} required />
          </Field>
          <Field label="Password" hint={up ? "At least 10 characters." : undefined}>
            <input
              name="password"
              type="password"
              autoComplete={up ? "new-password" : "current-password"}
              minLength={up ? 10 : undefined}
              required
            />
          </Field>
          {up && (
            <Field label="Workspace name" hint="Usually your company or project.">
              <input name="workspace" autoComplete="organization" required />
            </Field>
          )}
          {error && (
            <p className="error" role="alert">
              {error}
            </p>
          )}
          <button type="submit" className="primary full" disabled={busy}>
            {up ? "Create account" : "Sign in"}
          </button>
        </form>
        {config.oidc && (
          <>
            <div className="or">or</div>
            <a className="button full" href={config.oidc.start}>
              Sign in with {config.oidc.label}
            </a>
          </>
        )}
        {config.signup && (
          <p className="auth-foot">
            {up ? "Already have an account?" : "New to xtrackr?"}{" "}
            <button type="button" className="link" onClick={toggle}>
              {up ? "Sign in" : "Create an account"}
            </button>
          </p>
        )}
      </div>
    </main>
  )
}
