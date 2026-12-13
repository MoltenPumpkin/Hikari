# Spotify

Hikari can play anything on Spotify by name: songs, artists, albums and
playlists, including your own.

| Say | What happens |
|---|---|
| "play Back in Black by AC/DC" | That song (title and artist are searched separately) |
| "play Daft Punk", "play some music by Queen" | The artist's popular songs |
| "play the album Thriller", "play the Abbey Road album" | The album |
| "play my workout playlist" | Your own playlist of that name first, then any public one |
| "play my liked songs" | Your Liked Songs, shuffled |
| "queue Mr. Brightside", "add Yellow to the queue" | Adds a song to the queue |
| "like this song" | Saves what's playing to your Liked Songs |
| "shuffle on", "stop shuffling" | Shuffle |
| "pause", "next song", "what's playing" | Work with any media player, without signing in |

## Setting it up

You need **Spotify Premium**: Spotify only lets other apps start playback on
Premium accounts. Then run this once:

```bash
hikari spotify login
```

It asks for a **Client ID**. Spotify wants each person to use their own app
for this, and making one is free:

1. Open <https://developer.spotify.com/dashboard> and sign in.
2. Create an app. Any name and description will do.
3. Add the Redirect URI `http://127.0.0.1:8898/callback`.
4. Tick **Web API**, agree to the terms and save.
5. Copy the **Client ID** (not the client secret) into the terminal.

Your browser opens Spotify's sign-in page; agree, and the terminal says who
is signed in. Nothing else is needed: Hikari picks the sign-in up straight
away. `hikari spotify` shows the account and the devices music can play on;
`hikari spotify logout` forgets the sign-in.

Hikari never sees your password. It keeps only the Client ID and the tokens
Spotify hands back, in `~/.local/state/hikari/spotify.json`, readable by you
alone, and asks Spotify for a fresh token by itself when one runs out.

## Where the music plays

1. The device named in `spotify.device`, if you set one.
2. Otherwise wherever Spotify is already playing.
3. Otherwise this computer, if the Spotify app is open.
4. Otherwise any other computer, then any device (phone, speaker).
5. If nothing is open at all, Hikari starts the Spotify app (installed as a
   package, Flatpak or Snap) and plays there once it is ready. The app's
   window is minimised the moment it appears, so the music just starts (on
   X11; it may flash up for an instant first). `hide_app = false` leaves it
   on screen.

## Settings

```toml
[spotify]
enabled = true
device = "auto"     # or part of a device's name: "kitchen", "phone"
open_app = true     # open the Spotify app when there's nowhere to play
hide_app = true     # ...and keep its window minimised
```
