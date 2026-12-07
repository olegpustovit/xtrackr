# oidc-login

Discover the provider once at startup with `Provider::discover(config).await`.
Set the exact issuer, client ID and registered callback URL in `Config`.
Set a client secret for confidential clients. An empty scope list defaults to
`openid email profile`. A custom list supplies the scopes after `openid`.

1. Call `provider.begin(now)` with Unix seconds. If the returned URL is empty,
   fail the request. Otherwise, sign the flow with `flow.seal(&key)` using a
   server-only random key of at least 32 bytes. Reject an empty sealed value.
   Store it in a Secure, HttpOnly, SameSite=Lax cookie for up to 600 seconds,
   then redirect to the returned URL.
2. Clear the cookie on callback, open it with `Flow::open(&value, &key)?` and
   call `provider.finish(&flow, code, state, now).await?`.
3. Use the returned issuer and subject as the external identity and create an
   app session under your own account policy.

The flow cookie is authenticated and readable. The ID token is accepted only
from the direct token exchange, using TLS server validation under OpenID
Connect Core §3.1.3.7 in place of JWT signature validation. Plain HTTP is
allowed for loopback development providers.
