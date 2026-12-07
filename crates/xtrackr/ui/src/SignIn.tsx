import { useState } from "react"
import { api, message, type Config } from "./api"
import { oidcError } from "./App"
import { useRoute } from "./route"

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

  return (
    <div className="signin">
      <div className="signin-box">
        <div className="brand">xtrackr</div>
        {config.signup && (
          <div className="seg" role="group" aria-label="Account">
            <button type="button" aria-pressed={!up} onClick={() => setMode("in")}>
              Sign in
            </button>
            <button type="button" aria-pressed={up} onClick={() => setMode("up")}>
              Create account
            </button>
          </div>
        )}
        <form className="stack" onSubmit={submit}>
          <label className="field">
            <span className="cap">Username</span>
            <input name="username" autoComplete="username" required />
          </label>
          <label className="field">
            <span className="cap">Password</span>
            <input name="password" type="password" autoComplete={up ? "new-password" : "current-password"} required />
          </label>
          {up && (
            <label className="field">
              <span className="cap">Workspace name</span>
              <input name="workspace" required />
            </label>
          )}
          {(error || callbackError) && (
            <p className="error" role="alert">
              {error || oidcError(callbackError ?? "", config)}
            </p>
          )}
          <button type="submit" className="primary" disabled={busy}>
            {up ? "Create account" : "Sign in"}
          </button>
        </form>
        {config.oidc && (
          <>
            <div className="or">or</div>
            <a className="button" href={config.oidc.start}>
              Sign in with {config.oidc.label}
            </a>
          </>
        )}
      </div>
    </div>
  )
}
