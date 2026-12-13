# Music and Hikari

Music playing is the hardest thing for a voice assistant to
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

## While music plays

This applies wherever the music plays, headphones included: a headphone
socket can as easily have speakers plugged into it, so Hikari doesn't guess.

| What | Why |
|---|---|
| Every request needs "Hikari" first, even with the HUD shown | Without it, lyrics would be taken for requests |
| Anything heard without "Hikari" is ignored and left out of the transcript | Even a lyric that sounds like a command |
| The wake word gets stricter (`voice.music_wake_sensitivity`, 0.45 instead of 0.65) | Fewer false wakes from singing |
| The music goes down (`voice.duck_music`) from the moment you say "Hikari", comes up a little while Hikari answers (`voice.duck_music_speaking`), and goes straight back up when it has finished | So it hears you, you hear it, and the music never disappears |
| After a request Hikari doesn't keep listening: the gate shuts at once. Say "Hikari" again for the next one | So the music isn't taken for another request |
| A request that starts music ("play…", "next song") counts as music at once, before any player says so | So Hikari doesn't start listening openly while the song begins |

Every change fades over `voice.duck_fade_ms` (400 ms) rather than jumping,
evenly to the ear; if Hikari needs the music down again partway through a
fade back up, it turns round from wherever it got to.

Only a question (a confirmation, or a bare "Hikari" answered with "Yes?")
keeps the gate open for your answer. Hikari only turns
down the streams playing at that moment and only puts back a volume nobody has
changed meanwhile. A player that starts a new stream while the music is down
(Spotify does at each song) gets it at the low volume the sound server
remembers for that app, so Hikari brings that one back up too. Some players
also remember their own volume and put it back later (Spotify keeps its
slider in step with its stream, and can restore it at the next song), so for
fifteen minutes afterwards, a stream of that app found at one of the levels
Hikari held it at is put back where it was; a volume you set yourself is left
alone. The log (`~/.local/state/hikari/`) records each step; if there's no mixer it pauses the players instead and
resumes them afterwards. It never leaves the music down for more than a minute.

`duck_music` is on the mixer's scale, which is steeper than it looks: each
step down takes off more than the last. 0.4 (the default) is about 24 dB down:
clearly lower, still easy to hear. 0.6, the level while Hikari speaks, is about
13 dB down; 0.2 is quiet and 0.1 all but silent. Set `duck_music` to `1.0` to
never turn the music down, or `0.0` to pause instead.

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

`hikari-shell --preview --music wake-word` (or `listening`)
shows the panel with a made-up song.
