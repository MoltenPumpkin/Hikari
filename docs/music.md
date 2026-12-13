# Music and Hikari

Music playing on your speakers is the hardest thing for a voice assistant to
hear past: it is loud, it is right next to the microphone, and songs are full
of words. Hikari handles it in two layers.

## Layer 1: knowing music is on (always on)

Hikari knows music is playing in two ways:

- **Media players** (Spotify, browsers, VLC, anything that supports MPRIS) say
  when they are playing.
- **The speakers themselves.** While the HUD is shown, the speech worker also
  listens to what the speakers play (the sound server's "monitor" of the
  output), which catches music from anything. Sound has to stay loud for 1.5 s
  to count, so a notification doesn't, and music keeps counting for 4 s
  through the gap between songs.

It also checks where the sound goes: **headphones** (a headphone jack, or a
Bluetooth headset or headphones) can't be heard by the microphone, so none of
the below happens for them.

While music plays on the speakers and echo cancellation (below) is off:

| What | Why |
|---|---|
| Requests need "Hikari" again, even with the HUD shown | Without it, lyrics would be taken for requests |
| The wake word gets stricter (`voice.music_wake_sensitivity`, 0.45 instead of 0.65) | Fewer false wakes from singing |
| Words overheard without "Hikari" are dropped, unless they clearly match a command | Lyrics don't fill the transcript |
| The music is turned down to 20% (`voice.duck_music`) while Hikari listens or speaks | So it hears you, and you hear it |

The music comes back up about a second after Hikari finishes. Hikari only turns
down the streams playing at that moment and only puts back a volume nobody has
changed meanwhile; if there's no mixer it pauses the players instead and
resumes them afterwards. It never leaves the music down for more than a minute.
Set `voice.duck_music = 1.0` to never turn it down, or `0.0` to pause instead.

## Layer 2: echo cancellation (opt in)

```bash
hikari echo-cancel on
```

This loads the sound server's own echo canceller (WebRTC's, from PipeWire or
PulseAudio) around your speakers and microphone. Everything you play still
reaches your speakers unchanged, through a new output called **"Hikari echo
cancel"**, which becomes the default; the canceller uses it to know exactly
what the speakers play and subtracts that from the microphone. Hikari listens
to the cleaned microphone; other apps keep the microphone they had.

With it on, music on the speakers needs none of Layer 1's restrictions except
the turning down: you can talk to Hikari without the wake word over music
while the HUD is shown. In tests on PipeWire 1.0, music alone was cancelled
completely, and speech over music came through about 11 dB down, still clear
enough to recognise. (Hikari turns WebRTC's noise suppression off: it cost
another 10 dB of your voice for no gain.)

| Command | |
|---|---|
| `hikari echo-cancel on` | Turn it on (saved as `voice.echo_cancel = true`) |
| `hikari echo-cancel off` | Turn it off; the default output goes back |
| `hikari echo-cancel` | Show whether it is on and what's playing |

Hikari follows you if you change outputs (plugging in a USB headset, say):
within five seconds the canceller moves to the new output. When Hikari stops,
the canceller is removed and your output is put back. If Hikari was killed
and left it behind, `hikari echo-cancel off` cleans it up.

Echo cancellation needs `pactl` (installed with PipeWire's PulseAudio server
or PulseAudio itself). Without it, Layer 1 still works.

## On the HUD

With music playing, the bottom left of the Core HUD shows **Now playing**: the
song, the artist and album, the player, and how far through it is. Under it, a
scope shows what happens to the music on its way to Hikari:

- From the left comes the music, drawn from its live spectrum.
- With echo cancellation on, its mirror image (the copy the canceller
  subtracts) chases it in, and the two cancel where they meet at the diamond.
  What comes out on the right is what Hikari hears: nearly flat over music,
  lifting (and marked **YOU**) when you speak. The chip below reads how far
  down the music is, such as **ECHO CANCEL · −24 dB**.
- Without it, the music runs into a **gate** that only "Hikari" opens, and
  what's left goes on in amber: **WAKE WORD ONLY**.
- On headphones the line goes flat: **HEADPHONES · NOT HEARD**.
- **DUCKED** shows while Hikari has the music turned down.

`hikari-shell --preview --music echo-cancel` (or `wake-word`, `headphones`)
shows the panel with a made-up song.
