# Music and Hikari

Music playing on your speakers is the hardest thing for a voice assistant to
hear past: it is loud, it is right next to the microphone, and songs are full
of words. Here is how Hikari keeps it from being taken for you.

## Knowing music is on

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

## While music plays on the speakers

| What | Why |
|---|---|
| Every request needs "Hikari" first, even with the HUD shown | Without it, lyrics would be taken for requests |
| Anything heard without "Hikari" is ignored and left out of the transcript | Even a lyric that sounds like a command |
| The wake word gets stricter (`voice.music_wake_sensitivity`, 0.45 instead of 0.65) | Fewer false wakes from singing |
| The music goes down to 10% (`voice.duck_music`) from the moment you say "Hikari" until it has answered | So it hears you, and you hear it |

The music comes back up about a second after Hikari finishes. Hikari only turns
down the streams playing at that moment and only puts back a volume nobody has
changed meanwhile; if there's no mixer it pauses the players instead and
resumes them afterwards. It never leaves the music down for more than a minute.

`duck_music` is on the mixer's scale, which is steeper than it looks: 0.1 is
very quiet, 0.3 is about half as loud to the ear. Set it to `1.0` to never turn
the music down, or `0.0` to pause instead.

Turning music down needs `pactl` (with PipeWire's PulseAudio server or
PulseAudio itself; `hikari doctor` checks for it). Without it Hikari pauses the
players instead.

## On the HUD

With music playing, the bottom left of the Core HUD shows **Now playing**: the
song, the artist and album, the player, and how far through it is. Under it, a
scope shows what happens to the music on its way to Hikari:

- From the left comes the music, drawn from its live spectrum, and it breaks
  against a shut **gate**: nothing gets through to Hikari. The chip reads
  **SAY "HIKARI" FIRST · MUSIC IGNORED**.
- Say "Hikari" and the gate slides **open**: the music shrinks as it is turned
  down, and your voice comes through on the right. **LISTENING · MUSIC TURNED
  DOWN**.
- On headphones the music fades out before it reaches anything:
  **HEADPHONES · NOT HEARD**.

`hikari-shell --preview --music wake-word` (or `listening`, `headphones`)
shows the panel with a made-up song.
