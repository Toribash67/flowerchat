// flowerchat in the browser: voice, text chat and files with the people in
// a room, whether they use the app or a browser. Screens are not shared or
// watched here; the page says who shares one, and where to get the app for
// it.
//
// It speaks the same protocol as the app (see the README): the server only
// introduces peers, and each pair of peers has one RTCPeerConnection with
// the voice, a data channel named "control" for mute state, chat and word
// of files, and one named "files" for the files themselves.
'use strict';

const $ = (id) => document.getElementById(id);

/** Quieter than this, in dBFS, is not speaking. The app's threshold. */
const SPEAKING_ABOVE_DB = -40;
/** How long "Speaking" stays after the last loud moment. */
const SPEAKING_HOLD_MS = 300;
/** The bottom of the level meters. */
const METER_FLOOR_DB = -60;
/** The server's limit for names and rooms, which it counts in bytes. */
const MAX_NAME_BYTES = 64;
const MAX_CHAT_CHARS = 2000;
const MAX_TIMELINE = 500;

// What is remembered between visits. Storage may be unavailable (private
// windows, blocked site data), in which case nothing is remembered.
const settings = Object.assign(
  { name: '', room: 'lounge', invite: '', mic: '', speaker: '', echo: true, noise: true, gain: true, volumes: {} },
  readSettings(),
);

function readSettings() {
  try {
    return JSON.parse(localStorage.getItem('flowerchat') || '{}');
  } catch {
    return {};
  }
}

function saveSettings() {
  try {
    localStorage.setItem('flowerchat', JSON.stringify(settings));
  } catch {
    // Not remembered, then.
  }
}

// ---------------------------------------------------------------------------
// Sound: the microphone, the levels, and where sound is played.

let audioContext = null;

// A page that joined by itself, from ?autojoin, starts its sound on the
// first click instead.
document.addEventListener('pointerdown', () => {
  if (audioContext && audioContext.state === 'suspended') audioContext.resume().catch(() => {});
});

/** Made on the first click, as browsers only start sound after one. */
function audio() {
  if (!audioContext) audioContext = new AudioContext();
  if (audioContext.state === 'suspended') audioContext.resume().catch(() => {});
  return audioContext;
}

/** Measures how loud a stream is, without playing it. */
function levelOf(stream) {
  const analyser = audio().createAnalyser();
  analyser.fftSize = 1024;
  const source = audio().createMediaStreamSource(stream);
  source.connect(analyser);
  const samples = new Float32Array(analyser.fftSize);
  return {
    db() {
      analyser.getFloatTimeDomainData(samples);
      let sum = 0;
      for (const s of samples) sum += s * s;
      const rms = Math.sqrt(sum / samples.length);
      return rms > 0 ? 20 * Math.log10(rms) : -Infinity;
    },
    stop() {
      source.disconnect();
    },
  };
}

function meterWidth(db) {
  const level = (db - METER_FLOOR_DB) / -METER_FLOOR_DB;
  return `${Math.round(Math.min(1, Math.max(0, level)) * 100)}%`;
}

/**
 * What we send: the microphone's track, or silence when there is no
 * microphone. Every connection is given `mic.track`, and gets the new one
 * whenever the microphone changes.
 */
const mic = {
  stream: null,
  track: null,
  level: null,
  /** Whether `track` is a real microphone rather than silence. */
  live: false,
  /** Why there is no microphone, if there is none. */
  problem: null,
};

function micConstraints() {
  return {
    audio: {
      deviceId: settings.mic ? { exact: settings.mic } : undefined,
      echoCancellation: settings.echo,
      noiseSuppression: settings.noise,
      autoGainControl: settings.gain,
    },
  };
}

/**
 * Opens the microphone, or opens it again after a setting changed. Falls
 * back to the system default when the chosen one is gone. Returns whether
 * a microphone is open.
 */
async function openMic() {
  let stream;
  try {
    stream = await navigator.mediaDevices.getUserMedia(micConstraints());
  } catch (err) {
    if (settings.mic && (err.name === 'OverconstrainedError' || err.name === 'NotFoundError')) {
      try {
        stream = await navigator.mediaDevices.getUserMedia({
          audio: { ...micConstraints().audio, deviceId: undefined },
        });
      } catch (again) {
        err = again;
      }
    }
    if (!stream) {
      useMicStream(null, micProblem(err));
      return false;
    }
  }
  useMicStream(stream, null);
  listDevices();
  return true;
}

function micProblem(err) {
  if (!navigator.mediaDevices) return 'This page has to be opened over HTTPS to use a microphone.';
  switch (err && err.name) {
    case 'NotAllowedError':
      return 'The browser was not allowed to use the microphone. It can be allowed in the address bar.';
    case 'NotFoundError':
      return 'No microphone was found.';
    case 'NotReadableError':
      return 'The microphone is busy or could not be opened.';
    default:
      return `The microphone could not be opened: ${err ? err.message : 'unknown reason'}.`;
  }
}

/** Puts `stream` in use, or silence when it is null. */
function useMicStream(stream, problem) {
  const old = mic.stream;
  if (mic.level) mic.level.stop();
  if (stream) {
    mic.stream = stream;
    mic.track = stream.getAudioTracks()[0];
    mic.live = true;
    // Unplugged: carry on with whatever the system uses now.
    mic.track.onended = () => {
      if (mic.track && mic.track.readyState === 'ended') openMic();
    };
  } else {
    // Something to send all the same, so that a microphone that turns up
    // later is only a track swapped in, without negotiating again.
    const silence = audio().createMediaStreamDestination();
    mic.stream = silence.stream;
    mic.track = silence.stream.getAudioTracks()[0];
    mic.live = false;
  }
  mic.problem = problem;
  mic.level = mic.live ? levelOf(mic.stream) : null;
  mic.track.enabled = !call.muted;
  if (old && old !== mic.stream) {
    for (const track of old.getTracks()) track.stop();
  }
  for (const peer of call.peers.values()) {
    if (peer.sender) peer.sender.replaceTrack(mic.track).catch(() => {});
  }
  renderMic();
}

function closeMic() {
  if (mic.level) mic.level.stop();
  if (mic.stream) for (const track of mic.stream.getTracks()) track.stop();
  Object.assign(mic, { stream: null, track: null, level: null, live: false, problem: null });
  renderMic();
}

function renderMic() {
  $('mic-try').textContent = mic.live ? 'Stop trying' : 'Try the microphone';
  $('mic-try').hidden = call.joined;
  $('mic-note').hidden = !mic.problem;
  $('mic-note').textContent = mic.problem || '';
  if (call.joined) renderMe();
}

/** Lists the microphones and speakers in the audio panel. */
async function listDevices() {
  if (!navigator.mediaDevices || !navigator.mediaDevices.enumerateDevices) return;
  let devices;
  try {
    devices = await navigator.mediaDevices.enumerateDevices();
  } catch {
    return;
  }
  fillDevices($('mic'), devices.filter((d) => d.kind === 'audioinput'), settings.mic);
  const outputs = devices.filter((d) => d.kind === 'audiooutput');
  // Choosing where sound goes takes setSinkId, and the browser has to say
  // which outputs there are; not every browser does both.
  $('speaker').disabled = !canChooseSpeakers() || outputs.length === 0;
  fillDevices($('speaker'), canChooseSpeakers() ? outputs : [], settings.speaker);

  // A microphone that was chosen and has come back is used again.
  if (mic.live && settings.mic && mic.track.getSettings().deviceId !== settings.mic
      && devices.some((d) => d.kind === 'audioinput' && d.deviceId === settings.mic)) {
    openMic();
  }
}

function canChooseSpeakers() {
  return typeof HTMLMediaElement.prototype.setSinkId === 'function';
}

/** Fills a device list. The first entry is always the system's default. */
function fillDevices(select, devices, chosen) {
  // Chrome lists the default under the id "default", with the name of the
  // device it is at the moment.
  const fallback = devices.find((d) => d.deviceId === 'default');
  const named = devices.filter((d) => d.deviceId && d.deviceId !== 'default' && d.deviceId !== 'communications');
  const options = [['', fallback && fallback.label ? `System default (${fallback.label.replace(/^Default - /, '')})` : 'System default']];
  for (const device of named) {
    options.push([device.deviceId, device.label || 'Unnamed device']);
  }
  // Something chosen that is gone for now stays chosen, for when it returns.
  if (chosen && !options.some(([id]) => id === chosen)) {
    options.push([chosen, 'Not connected']);
  }
  select.replaceChildren(...options.map(([id, label]) => new Option(label, id)));
  select.value = chosen;
}

/** Sends every voice, and the test sound, where the speakers setting says. */
function routeSound(element) {
  if (canChooseSpeakers()) {
    element.setSinkId(settings.speaker || '').catch(() => {
      // A device that went away: back to the default.
      element.setSinkId('').catch(() => {});
    });
  }
}

/** Two short notes, made here rather than downloaded. */
function testSound() {
  const rate = 48000;
  const notes = [[659.25, 0.18], [987.77, 0.32]];
  const total = notes.reduce((sum, [, length]) => sum + length, 0);
  const count = Math.floor(rate * total);
  const view = new DataView(new ArrayBuffer(44 + count * 2));
  const text = (offset, s) => [...s].forEach((c, i) => view.setUint8(offset + i, c.charCodeAt(0)));
  text(0, 'RIFF'); view.setUint32(4, 36 + count * 2, true); text(8, 'WAVE');
  text(12, 'fmt '); view.setUint32(16, 16, true); view.setUint16(20, 1, true); view.setUint16(22, 1, true);
  view.setUint32(24, rate, true); view.setUint32(28, rate * 2, true); view.setUint16(32, 2, true); view.setUint16(34, 16, true);
  text(36, 'data'); view.setUint32(40, count * 2, true);
  let i = 0;
  for (const [frequency, length] of notes) {
    const n = Math.floor(rate * length);
    for (let k = 0; k < n && i < count; k++, i++) {
      const envelope = Math.min(1, k / 400) * Math.exp((-4 * k) / n);
      view.setInt16(44 + i * 2, Math.sin((2 * Math.PI * frequency * k) / rate) * envelope * 0.3 * 32767, true);
    }
  }
  return URL.createObjectURL(new Blob([view], { type: 'audio/wav' }));
}

let testSoundUrl = null;

$('speaker-test').addEventListener('click', () => {
  testSoundUrl = testSoundUrl || testSound();
  const player = new Audio(testSoundUrl);
  routeSound(player);
  player.play().catch(() => {});
});

$('mic-try').addEventListener('click', async () => {
  audio();
  if (mic.live) closeMic();
  else await openMic();
});

$('mic').addEventListener('change', () => {
  settings.mic = $('mic').value;
  saveSettings();
  if (mic.stream) openMic();
});

$('speaker').addEventListener('change', () => {
  settings.speaker = $('speaker').value;
  saveSettings();
  for (const peer of call.peers.values()) routeSound(peer.audio);
});

for (const [id, key] of [['echo', 'echo'], ['noise', 'noise'], ['gain', 'gain']]) {
  $(id).checked = settings[key];
  $(id).addEventListener('change', () => {
    settings[key] = $(id).checked;
    saveSettings();
    // Browsers differ in what they change on a running track, so the
    // microphone is opened anew with the new setting.
    if (mic.live) openMic();
  });
}

if (navigator.mediaDevices) {
  navigator.mediaDevices.addEventListener('devicechange', listDevices);
}

// ---------------------------------------------------------------------------
// The call.

/** Whether the field for another room holds what the user put there. */
let roomTyped = false;

const call = {
  ws: null,
  joined: false,
  myId: null,
  myName: '',
  room: '',
  iceServers: [],
  muted: false,
  deafened: false,
  joinedAt: 0,
  peers: new Map(),
  /** Why the last attempt to be in a room ended, if not by leaving. */
  ending: null,
  /** The room last asked for, to try again without a microphone. */
  wanted: '',
};

function sendToServer(msg) {
  if (call.ws && call.ws.readyState === WebSocket.OPEN) call.ws.send(JSON.stringify(msg));
}

function signal(to, data) {
  sendToServer({ type: 'signal', to, data });
}

function bytes(s) {
  return new TextEncoder().encode(s).length;
}

/** Joins `room`: the one clicked in the list, or the one typed. */
async function join(withMic, room = $('room').value.trim()) {
  const name = $('name').value.trim();
  const invite = inviteIn($('invite-token').value);
  const problem = !name ? 'Enter a name.'
    : !room ? 'Enter the name of a room, or pick one from the list.'
    : !invite && !$('invite-field').hidden ? 'This server needs an invite. Enter the token you were sent.'
    : bytes(name) > MAX_NAME_BYTES ? 'That name is too long.'
    : bytes(room) > MAX_NAME_BYTES ? 'That room name is too long.'
    : null;
  showJoinError(problem);
  if (problem) return;

  call.wanted = room;
  settings.name = name;
  settings.room = room;
  saveSettings();
  useInvite(invite);
  audio();

  $('join-button').disabled = true;
  $('join-listening').hidden = true;
  if (withMic && !mic.live && !(await openMic())) {
    $('join-button').disabled = false;
    showJoinError(mic.problem);
    $('join-listening').hidden = false;
    return;
  }
  if (!withMic && !mic.stream) useMicStream(null, mic.problem);
  // Without a microphone, the others are told we are muted, which is true.
  call.muted = !mic.live;
  mic.track.enabled = !call.muted;

  call.myName = name;
  call.room = room;
  call.ending = null;
  const scheme = location.protocol === 'https:' ? 'wss' : 'ws';
  const ws = new WebSocket(`${scheme}://${location.host}/ws`);
  call.ws = ws;
  ws.onopen = () => ws.send(JSON.stringify({ type: 'join', room, name, invite: invite || undefined }));
  ws.onmessage = (event) => {
    let msg;
    try {
      msg = JSON.parse(event.data);
    } catch {
      return;
    }
    onServerMessage(msg);
  };
  ws.onclose = () => {
    if (call.ws !== ws) return;
    const reason = call.ending
      || (call.joined ? 'The connection to the server was lost.' : 'The server could not be reached.');
    leave(reason);
  };
}

/** Leaves the room we are in for another one, with or without a
    microphone as we were. */
function moveTo(room) {
  const withMic = mic.live;
  leave();
  join(withMic, room);
}

// The token in what was pasted: the token itself, or a link carrying it.
function inviteIn(pasted) {
  const text = pasted.trim();
  const at = text.indexOf('invite=');
  return (at < 0 ? text : text.slice(at + 'invite='.length)).split(/[&#]/)[0];
}

// Asks the server whether it only lets invited people in, and shows the
// field for the invite if so. An older server does not answer, and has no
// invites.
async function askAboutInvites() {
  try {
    const response = await fetch('/api/server');
    if (response.ok && (await response.json()).invites) $('invite-field').hidden = false;
  } catch {
    // Joining will tell.
  }
}

// ---------------------------------------------------------------------------
// The rooms there are and who is in them, which the server tells over a
// connection of its own, before joining and in a room alike.

const rooms = {
  ws: null,
  /** The rooms as last told, or null while they are not known. */
  list: null,
  /** Why the server will not tell, if it said so. */
  refusal: null,
  /** The invite the connection was opened with. */
  invite: '',
  retryMs: 1000,
  timer: null,
};

/** Asks for the rooms, in place of any connection that already does. */
function watchRooms() {
  clearTimeout(rooms.timer);
  if (rooms.ws) {
    rooms.ws.onclose = null;
    rooms.ws.close();
  }
  rooms.invite = settings.invite;
  rooms.refusal = null;
  const scheme = location.protocol === 'https:' ? 'wss' : 'ws';
  const ws = new WebSocket(`${scheme}://${location.host}/ws`);
  rooms.ws = ws;
  ws.onopen = () => ws.send(JSON.stringify({ type: 'watch', invite: rooms.invite || undefined }));
  ws.onmessage = (event) => {
    let msg;
    try {
      msg = JSON.parse(event.data);
    } catch {
      return;
    }
    if (msg.type === 'rooms' && Array.isArray(msg.rooms)) {
      rooms.list = msg.rooms;
      rooms.retryMs = 1000;
      renderRooms();
    } else if (msg.type === 'error') {
      rooms.refusal = String(msg.message);
    }
  };
  ws.onclose = () => {
    if (rooms.ws !== ws) return;
    rooms.ws = null;
    rooms.list = null;
    renderRooms();
    // A server that said no says the same when asked again: one that wants
    // an invite, or one from before rooms were listed, which gives up
    // waiting for a join. A connection that just dropped is tried again,
    // after longer and longer.
    if (rooms.refusal) return;
    rooms.timer = setTimeout(watchRooms, rooms.retryMs);
    rooms.retryMs = Math.min(rooms.retryMs * 2, 30000);
  };
}

/** Remembers the invite, and asks for the rooms anew if it changed: which
    rooms are told of depends on it. */
function useInvite(invite) {
  settings.invite = invite;
  saveSettings();
  if (invite !== rooms.invite) watchRooms();
}

/** One room of the list: its name to click, and under it who is there. */
function roomEntry(room) {
  const current = call.joined && room.name === call.room;
  const row = document.createElement('button');
  row.type = 'button';
  row.className = current ? 'room-row current' : 'room-row';
  if (current) row.setAttribute('aria-current', 'true');
  row.title = current ? 'You are here' : `Join ${room.name}`;
  row.innerHTML = icon('speaker');
  const name = document.createElement('span');
  name.textContent = room.name;
  row.append(name);
  row.addEventListener('click', () => {
    if (current || $('join-button').disabled) return;
    if (call.joined) moveTo(room.name);
    else join(true, room.name);
  });

  const peers = Array.isArray(room.peers) ? room.peers : [];
  if (!peers.length) return [row];
  const members = document.createElement('ul');
  members.className = 'members';
  for (const peer of peers) {
    const member = document.createElement('li');
    const me = current && peer.id === call.myId;
    member.textContent = me ? `${peer.name} (you)` : peer.name;
    if (me) member.className = 'you';
    members.append(member);
  }
  return [row, members];
}

function renderRooms() {
  const list = rooms.list || [];
  // Each list gets rows of its own: an element is in one place only.
  for (const id of ['lobby-rooms', 'room-rooms']) {
    $(id).replaceChildren(...list.flatMap(roomEntry));
  }
  $('room-rooms-section').hidden = !rooms.list;
  const note = !rooms.refusal ? null
    : rooms.refusal.includes('invite')
      ? (rooms.invite ? `The server said: ${rooms.refusal}.` : 'Enter your invite to see the rooms.')
    : 'This server does not list its rooms. Enter the name of one below.';
  $('rooms-note').hidden = !note;
  $('rooms-note').textContent = note || '';
  // The room typed last time is in the list now, to click.
  if (!roomTyped && list.some((room) => room.name === $('room').value)) $('room').value = '';
}

function showJoinError(text) {
  $('join-error').hidden = !text;
  $('join-error').textContent = text || '';
}

function onServerMessage(msg) {
  switch (msg.type) {
    case 'welcome':
      call.myId = msg.id;
      call.iceServers = msg.iceServers || [];
      enterRoom(msg.peers.map((peer) => peer.name));
      for (const peer of msg.peers) addPeer(peer.id, peer.name);
      render();
      break;
    case 'peer-joined':
      happened({ who: msg.name, what: 'arrived' });
      addPeer(msg.id, msg.name);
      render();
      break;
    case 'peer-left': {
      const peer = call.peers.get(msg.id);
      if (peer) happened({ who: peer.name, what: 'left' });
      removePeer(msg.id);
      render();
      break;
    }
    case 'signal':
      onSignal(msg.from, msg.data || {});
      break;
    case 'error':
      call.ending = `The server said: ${msg.message}.`;
      break;
  }
}

/** Shows the room we have come into, where the people named `with` are already. */
function enterRoom(withThem) {
  call.joined = true;
  call.joinedAt = Date.now();
  call.deafened = false;
  $('join-button').disabled = false;
  $('lobby').hidden = true;
  $('room-view').hidden = false;
  $('room-stage').append($('audio-panel'));
  $('room-name').textContent = call.room;
  $('me-name').textContent = call.myName;
  $('fact-server').textContent = location.host;
  $('fact-server').title = location.host;
  $('timeline').replaceChildren();
  line = null;
  heading = null;
  unread = 0;
  below = 0;
  renderBelow();
  setTab('people');
  // The address now leads back to this room.
  history.replaceState(null, '', `?room=${encodeURIComponent(call.room)}`);
  happened({ room: call.room, with: withThem });
  renderMic();
  renderRooms();
}

/** Leaves the room, if in one, and shows the lobby with `reason`, if any. */
function leave(reason) {
  for (const id of [...call.peers.keys()]) removePeer(id);
  if (call.ws) {
    const ws = call.ws;
    call.ws = null;
    ws.onclose = null;
    ws.close();
  }
  call.joined = false;
  call.muted = false;
  forgetFiles();
  closeMic();
  $('room-view').hidden = true;
  $('lobby').hidden = false;
  $('lobby-audio').append($('audio-panel'));
  $('join-button').disabled = false;
  showJoinError(reason || null);
  document.title = 'flowerchat';
  renderMic();
  renderRooms();
}

// One connection per peer. Whoever has the lower id makes the offer, as the
// app does; the rest is "perfect negotiation", with the higher id giving
// way, so that a renegotiation from either side settles too.
function addPeer(id, name) {
  if (call.peers.has(id)) return;
  const pc = new RTCPeerConnection({ iceServers: call.iceServers });
  const peer = {
    id,
    name,
    pc,
    weOffer: call.myId < id,
    polite: call.myId > id,
    makingOffer: false,
    ignoreOffer: false,
    state: 'connecting',
    muted: false,
    sharing: null,
    level: null,
    lastLoud: 0,
    stats: {},
    previous: null,
    voiceMid: null,
    /** The files this peer has told us of, by their numbers. */
    offers: new Map(),
  };
  call.peers.set(id, peer);

  peer.audio = new Audio();
  peer.audio.autoplay = true;
  peer.audio.muted = call.deafened;
  peer.audio.volume = volumeFor(name);
  routeSound(peer.audio);

  peer.sender = pc.addTrack(mic.track, mic.stream);

  peer.control = pc.createDataChannel('control', { negotiated: true, id: 0 });
  peer.control.onopen = () => sendTo(peer, { muted: call.muted });
  peer.control.onmessage = (event) => onControl(peer, event.data);
  // A peer from before files has no such channel, and never asks for one.
  peer.files = pc.createDataChannel('files', { negotiated: true, id: 1 });
  peer.files.binaryType = 'arraybuffer';
  peer.files.onmessage = (event) => onPiece(peer, event.data);

  pc.onnegotiationneeded = async () => {
    // The answering side waits for the first offer.
    if (!peer.weOffer && !pc.remoteDescription) return;
    try {
      peer.makingOffer = true;
      await pc.setLocalDescription();
      signal(id, { description: forGstreamer(pc.localDescription) });
    } catch (err) {
      console.warn(`offer to ${name} failed`, err);
    } finally {
      peer.makingOffer = false;
    }
  };
  pc.onicecandidate = ({ candidate }) => {
    if (candidate) signal(id, { candidate });
  };
  pc.ontrack = (event) => onTrack(peer, event);
  pc.onconnectionstatechange = () => onConnectionState(peer);

  buildRow(peer);
}

async function onSignal(from, { description, candidate }) {
  const peer = call.peers.get(from);
  if (!peer) return;
  const pc = peer.pc;
  try {
    if (description) {
      const collision = description.type === 'offer'
        && (peer.makingOffer || pc.signalingState !== 'stable');
      peer.ignoreOffer = !peer.polite && collision;
      if (peer.ignoreOffer) return;
      await pc.setRemoteDescription(description);
      if (description.type === 'offer') {
        await pc.setLocalDescription();
        signal(from, { description: forGstreamer(pc.localDescription) });
      }
    } else if (candidate) {
      try {
        await pc.addIceCandidate(candidate);
      } catch (err) {
        // Candidates of an offer we ignored are expected to fail.
        if (!peer.ignoreOffer) throw err;
      }
    }
  } catch (err) {
    console.warn(`signaling with ${peer.name} failed`, err);
  }
}

/**
 * GStreamer, which the app is built on, turns down a whole description if
 * one of its media sections lacks ICE credentials or a DTLS role. Browsers
 * leave them out of the sections they refuse, as the standard allows:
 * Firefox refuses the app's HEVC video, for one. Such sections are given
 * those of the first section, which they would share anyway. Only what is
 * sent changes; the browser keeps its own description.
 */
function forGstreamer(description) {
  const sdp = description.sdp;
  const shared = ['ice-ufrag', 'ice-pwd', 'setup']
    .map((key) => sdp.match(new RegExp(`^a=${key}:[^\\r\\n]*`, 'm')))
    .filter(Boolean)
    .map((match) => match[0]);
  const [session, ...media] = sdp.replace(/\r?\n$/, '').split(/\r?\n(?=m=)/);
  const fixed = media.map((section) => {
    const missing = shared.filter((line) => !section.includes(`\na=${line.slice(2, line.indexOf(':'))}:`));
    return [section, ...missing].join('\r\n');
  });
  return { type: description.type, sdp: `${[session, ...fixed].join('\r\n')}\r\n` };
}

/**
 * The app offers more than a voice: video, and a second audio stream for
 * the sound of a shared screen. Only the voice is played. It is the first
 * audio in the offer, and so in the answer too.
 */
function firstAudioMid(sdp) {
  for (const section of sdp.split(/\r?\n(?=m=)/)) {
    if (section.startsWith('m=audio')) {
      const mid = section.match(/^a=mid:(\S+)/m);
      return mid ? mid[1] : null;
    }
  }
  return null;
}

function onTrack(peer, event) {
  if (event.track.kind !== 'audio') return;
  const remote = peer.pc.remoteDescription;
  const voiceMid = remote ? firstAudioMid(remote.sdp) : null;
  if (voiceMid !== null && event.transceiver.mid !== voiceMid) return;
  peer.voiceMid = event.transceiver.mid;
  const stream = new MediaStream([event.track]);
  peer.audio.srcObject = stream;
  peer.audio.play().catch(() => {});
  if (peer.level) peer.level.stop();
  peer.level = levelOf(stream);
}

function onConnectionState(peer) {
  const state = peer.pc.connectionState;
  if (state === peer.state) return;
  peer.state = state;
  const what = { connected: 'connected', disconnected: 'lost', failed: 'unreachable' }[state];
  if (what) happened({ who: peer.name, what });
  // Whoever offered tries again on other paths.
  if (state === 'failed' && peer.weOffer) peer.pc.restartIce();
  render();
}

function onControl(peer, data) {
  let msg;
  try {
    msg = JSON.parse(data);
  } catch {
    return;
  }
  if (typeof msg.muted === 'boolean') {
    // The list of people shows it. In the timeline a line for each time
    // someone mutes would come between what is said.
    peer.muted = msg.muted;
  }
  if (typeof msg.chat === 'string') {
    say(peer.name, msg.chat.slice(0, MAX_CHAT_CHARS), peer.id);
  }
  if ('sharing' in msg) {
    const sharing = msg.sharing && typeof msg.sharing === 'object' ? msg.sharing : null;
    if (sharing && !peer.sharing) happened({ text: `${peer.name} started sharing a screen` });
    if (!sharing && peer.sharing) happened({ text: `${peer.name} stopped sharing` });
    peer.sharing = sharing;
  }
  if ('file' in msg) onOffer(peer, msg.file);
  if (Number.isSafeInteger(msg.fetch)) onFetch(peer, msg.fetch);
  if (Number.isSafeInteger(msg.gone)) onGone(peer, msg.gone);
  // "watch" asks for our screen, which a browser does not share.
  render();
}

function sendTo(peer, msg) {
  if (peer.control.readyState === 'open') {
    peer.control.send(JSON.stringify(msg));
    return true;
  }
  return false;
}

function broadcast(msg) {
  let sent = 0;
  for (const peer of call.peers.values()) if (sendTo(peer, msg)) sent++;
  return sent;
}

function removePeer(id) {
  const peer = call.peers.get(id);
  if (!peer) return;
  if (peer.level) peer.level.stop();
  filesLeftWith(peer);
  peer.pc.close();
  peer.audio.srcObject = null;
  peer.row.remove();
  call.peers.delete(id);
}

function volumeFor(name) {
  const volume = settings.volumes[name];
  return typeof volume === 'number' ? Math.min(1, Math.max(0, volume)) : 1;
}

// ---------------------------------------------------------------------------
// Your own controls.

function setMuted(muted) {
  if (!mic.live) muted = true;
  call.muted = muted;
  mic.track.enabled = !muted;
  broadcast({ muted });
  renderMe();
}

function setDeafened(deafened) {
  call.deafened = deafened;
  for (const peer of call.peers.values()) peer.audio.muted = deafened;
  renderMe();
}

$('mute').addEventListener('click', async () => {
  // Without a microphone, unmuting first tries to open one.
  if (!mic.live && call.muted) {
    if (!(await openMic())) {
      log(mic.problem);
      return;
    }
  }
  setMuted(!call.muted);
});
$('deafen').addEventListener('click', () => setDeafened(!call.deafened));
$('leave').addEventListener('click', () => leave());

// The link carries the room and nothing else: not the invite of whoever
// copied it.
$('copy-link').addEventListener('click', async () => {
  const link = `${location.origin}/?room=${encodeURIComponent(call.room)}`;
  try {
    await navigator.clipboard.writeText(link);
    $('copy-link').textContent = 'Link copied';
  } catch {
    window.prompt('A link to this room:', link);
  }
  setTimeout(() => { $('copy-link').textContent = 'Copy room link'; }, 2000);
});

function icon(name) {
  return `<svg viewBox="0 0 16 16" aria-hidden="true"><use href="#i-${name}"/></svg>`;
}

// ---------------------------------------------------------------------------
// The timeline: chat, and what happens in the room.

let unread = 0;
/** How many messages came in below what is being read. */
let below = 0;
/** For how many minutes a heading, or a line about the room, holds. */
const HOLDS_FOR = 5;
/** The line about the room that is still being added to, if any. */
let line = null;
/** Whose heading the last message is under, and since when, if any. */
let heading = null;

function clock() {
  return new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false });
}

/** Whether what began at `since` still holds at `now`, both as the clock shows them. Past midnight it begins again. */
function holds(since, now) {
  const minutes = (time) => {
    const [hours, rest] = time.split(':').map(Number);
    return hours * 60 + rest;
  };
  return (minutes(now) + 1440 - minutes(since)) % 1440 < HOLDS_FOR;
}

/** "alex", "alex and sam", "alex, sam and jo". */
function names(list) {
  return list.length < 2 ? list.join('') : `${list.slice(0, -1).join(', ')} and ${list.at(-1)}`;
}

/**
 * One line for all of `run`, which happened in this order, as the app has
 * it in its timeline.rs. Each is one of `{ room, with }` for our coming
 * into the room, `{ who, what }`, and `{ text }` for anything else.
 */
function told(run) {
  const WHAT = {
    arrived: 'joined, connecting',
    joined: 'joined',
    connected: 'connected',
    lost: 'lost connection',
    unreachable: 'could not be reached',
    left: 'left',
  };
  const pieces = [];
  for (const { ...piece } of run) {
    if (piece.what === 'connected') {
      // That the connection came about is what one expects of someone who
      // was just said to be here.
      const last = pieces.findLast((one) => (one.with ? one.with.includes(piece.who) : one.who === piece.who));
      if (last && last.with) continue;
      if (last && last.what === 'arrived') {
        last.what = 'joined';
        continue;
      }
    }
    pieces.push(piece);
  }
  const lines = [];
  for (let at = 0; at < pieces.length; at++) {
    const piece = pieces[at];
    if (piece.with) {
      lines.push(`You joined ${piece.room}${piece.with.length ? `, with ${names(piece.with)}` : ''}`);
    } else if (piece.what) {
      const who = [piece.who];
      while (at + 1 < pieces.length && pieces[at + 1].what === piece.what) who.push(pieces[++at].who);
      lines.push(`${names(who)} ${WHAT[piece.what]}`);
    } else {
      lines.push(piece.text);
    }
  }
  return lines.join(' · ');
}

/** How far the chat is scrolled from its end. */
function fromEnd() {
  const timeline = $('timeline');
  return timeline.scrollHeight - timeline.scrollTop - timeline.clientHeight;
}

function toEnd() {
  $('timeline').scrollTop = $('timeline').scrollHeight;
}

function append(entry) {
  const timeline = $('timeline');
  const atBottom = fromEnd() < 40;
  timeline.append(entry);
  while (timeline.childElementCount > MAX_TIMELINE) {
    const first = timeline.firstElementChild;
    // What went on under the heading of the oldest message gets it.
    const next = first.nextElementSibling;
    const head = first.querySelector(':scope > .head');
    if (head && next.classList.contains('goes-on')) {
      next.prepend(head);
      next.classList.remove('goes-on');
    }
    first.remove();
  }
  if (atBottom) toEnd();
}

/** Puts something that happened in the room in the timeline: in the line before it, if that is about the room too. */
function happened(what) {
  const now = clock();
  if (line && holds(line.since, now)) {
    line.run.push(what);
    atEndOver(() => { line.entry.textContent = `${line.since} · ${told(line.run)}`; });
    return;
  }
  const entry = el('div', 'event');
  entry.textContent = `${now} · ${told([what])}`;
  append(entry);
  line = { entry, since: now, run: [what] };
  heading = null;
}

/** Says something on a line of its own: that something went wrong, mostly. */
function log(text) {
  const entry = el('div', 'event');
  entry.textContent = `${clock()} · ${text}`;
  append(entry);
  line = null;
  heading = null;
}

/** Puts what `from` wrote or shared, as `body`, in the timeline. `by` is their id, and null for ourselves. */
function post(from, by, body) {
  const now = clock();
  const goesOn = heading !== null && heading.from === from && heading.by === by && holds(heading.since, now);
  const entry = el('div', 'message');
  entry.classList.toggle('mine', by === null);
  entry.classList.toggle('goes-on', goesOn);
  if (!goesOn) {
    const head = el('div', 'head');
    const who = el('span', 'from');
    who.textContent = from;
    const time = el('span', 'time');
    time.textContent = now;
    head.append(who, time);
    entry.append(head);
    heading = { from, by, since: now };
  }
  line = null;
  entry.append(body);
  append(entry);
  if (by === null) {
    // To what we just wrote, also from further up.
    toEnd();
    return;
  }
  if (chatShown() && fromEnd() >= 40) {
    below++;
    renderBelow();
  }
  if (!chatShown() || document.hidden) {
    unread++;
    renderUnread();
  }
}

/** The button that goes to what came in below what is being read. */
function renderBelow() {
  $('below').hidden = below === 0;
  $('below').textContent = `${below} new ↓`;
}

$('below').addEventListener('click', toEnd);
$('timeline').addEventListener('scroll', () => {
  if (!below || fromEnd() >= 8) return;
  below = 0;
  renderBelow();
});

function say(from, text, by = null) {
  const body = document.createElement('div');
  body.className = 'text';
  body.append(markdown(text));
  post(from, by, body);
}

/** Whether the chat can be seen: always in a wide window, on its tab otherwise. */
function chatShown() {
  return $('room-view').dataset.tab === 'chat' || window.matchMedia('(min-width: 900px)').matches;
}

function renderUnread() {
  $('unread').hidden = unread === 0;
  $('unread').textContent = unread;
  document.title = unread ? `(${unread}) ${call.room} · flowerchat` : `${call.room} · flowerchat`;
}

function clearUnread() {
  if (!unread) return;
  unread = 0;
  renderUnread();
}

$('composer').addEventListener('submit', (event) => {
  event.preventDefault();
  const text = $('message').value.trim().slice(0, MAX_CHAT_CHARS);
  if (!text) return;
  const sent = broadcast({ chat: text });
  say(call.myName, text);
  if (sent === 0) log(call.peers.size ? 'Nobody is connected yet, so nobody got that' : 'Nobody else is here to read that');
  $('message').value = '';
  fitMessage();
});

/** The field is as tall as what is written in it, up to a point. */
function fitMessage() {
  const field = $('message');
  field.style.height = 'auto';
  field.style.height = `${field.scrollHeight + 2}px`;
}
$('message').addEventListener('input', fitMessage);

// Enter sends, and Shift with Enter starts a new line, as in the app.
$('message').addEventListener('keydown', (event) => {
  if (event.key !== 'Enter' || event.shiftKey || event.isComposing) return;
  event.preventDefault();
  $('composer').requestSubmit();
});

// How a message is written: on the left what to type, and on the right
// what becomes of it, drawn as the chat draws it. Closed by a click
// elsewhere, and by Escape.
const EXAMPLES = [
  '**bold** *italic* ~~struck~~',
  '`code`',
  '```python\nprint("hi")\n```',
  '> a quote',
  '- a list',
  'LaTeX: $\\frac{a}{b}$',
  'Typst: $a/b$',
];

function showWriting(open) {
  const card = $('writing');
  // Drawn the first time it is opened, since the formulas in it take
  // fetching what draws them.
  if (open && !card.querySelector('.text')) {
    const rows = $('writing-examples');
    for (const example of EXAMPLES) {
      const typed = el('code');
      typed.textContent = example;
      const drawn = el('div', 'text');
      drawn.append(markdown(example));
      rows.append(typed, drawn);
    }
  }
  card.hidden = !open;
  $('how-to-write').setAttribute('aria-expanded', String(open));
}

$('how-to-write').addEventListener('click', () => showWriting($('writing').hidden));
document.addEventListener('pointerdown', (event) => {
  if (!$('writing').hidden && !event.target.closest('#writing, #how-to-write')) showWriting(false);
});
document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && !$('writing').hidden) {
    showWriting(false);
    $('how-to-write').focus();
  }
});

document.addEventListener('visibilitychange', () => {
  if (!document.hidden && chatShown()) clearUnread();
});

// ---------------------------------------------------------------------------
// Messages as Markdown. A message is somebody else's to write, so it is
// never made into HTML as text: every piece of it becomes an element or
// the text of one. Its links lead to a web page or a mail address, or
// nowhere. A link to a picture has the picture shown under it, which is
// the one thing fetched from where a message says: that tells the place
// that someone read the message, but not from which page.

function el(tag, className) {
  const made = document.createElement(tag);
  if (className) made.className = className;
  return made;
}

/** Whether a click may lead to `url`. */
function mayOpen(url) {
  return /^(?:https?:\/\/|mailto:)/i.test(url);
}

function anchor(url) {
  const link = el('a');
  link.href = url;
  link.title = url;
  link.target = '_blank';
  link.rel = 'noopener noreferrer';
  return link;
}

/** Whether `url` is the web address of a picture, going by how it ends. */
function isPictureAddress(url) {
  const match = /^https?:\/\/[^/?#]+\/([^?#]*)/i.exec(url || '');
  return !!match && /\.(?:png|jpe?g|gif|webp|bmp)$/i.test(match[1]);
}

/** Scrolls the chat down for a picture that has just got its height, if the chat was at its end. */
function keepAtEnd(image) {
  const timeline = $('timeline');
  if (timeline.scrollHeight - timeline.scrollTop - timeline.clientHeight < image.height + 80) {
    timeline.scrollTop = timeline.scrollHeight;
  }
}

/** The picture at `url`, to click through to. What is no picture after all is not shown. */
function linkedPicture(url) {
  const link = anchor(url);
  link.className = 'linked-picture';
  const image = el('img');
  image.alt = '';
  image.loading = 'lazy';
  image.referrerPolicy = 'no-referrer';
  image.addEventListener('error', () => link.remove());
  image.addEventListener('load', () => keepAtEnd(image));
  image.src = url;
  link.append(image);
  return link;
}

/** The web address `text` begins with, without what only ends a sentence. */
function bareUrl(text) {
  const match = /^https?:\/\/[^\s<>"]+/i.exec(text);
  if (!match) return null;
  let url = match[0];
  const count = (mark) => url.split(mark).length - 1;
  for (;;) {
    const last = url[url.length - 1];
    if (/[.,;:!?'"*_~\]}]/.test(last) || (last === ')' && count(')') > count('('))) url = url.slice(0, -1);
    else break;
  }
  return /^https?:\/\/[^/]/i.test(url) ? url : null;
}

const PUNCTUATION = /[!-/:-@[-`{-~]/;
const NAMED_LINK = /^!?\[((?:[^[\]\\]|\\.)*)\]\(\s*<?([^\s<>()]*(?:\([^\s<>()]*\)[^\s<>()]*)*)>?(?:\s+(?:"[^"]*"|'[^']*'))?\s*\)/;
const POINTED_LINK = /^<((?:https?:\/\/|mailto:)[^\s<>]+)>/i;
const CODE = /^(`+)(?!`)([\s\S]*?[^`])\1(?!`)/;

/** Puts the text of a paragraph into `into`, with its looks and links. */
function inline(text, into, inLink = false) {
  let plain = '';
  let at = 0;
  const flush = () => {
    if (plain) into.append(plain);
    plain = '';
  };
  const wrap = (tag, inner, marks) => {
    flush();
    const made = el(tag);
    inline(inner, made, inLink);
    into.append(made);
    at += inner.length + 2 * marks;
  };
  const word = (char) => /[\p{L}\p{N}]/u.test(char || '');
  const tight = (inner) => inner && !/^\s|\s$/.test(inner);

  while (at < text.length) {
    const char = text[at];
    const next = text[at + 1] || '';
    const before = at ? text[at - 1] : '';
    const rest = text.slice(at);
    let match;

    if (!inLink && (char === '$' || (char === '\\' && (next === '(' || next === '[')))) {
      const math = mathAt(text, at);
      if (math) {
        flush();
        into.append(formula(math.tex, math.display, math.latex));
        at += math.length;
        continue;
      }
    }
    if (char === '\\' && PUNCTUATION.test(next)) {
      plain += next;
      at += 2;
      continue;
    }
    if (char === '`' && (match = CODE.exec(rest))) {
      flush();
      const code = el('code');
      let inner = match[2];
      if (inner.length > 2 && inner.startsWith(' ') && inner.endsWith(' ') && inner.trim()) inner = inner.slice(1, -1);
      code.textContent = inner;
      into.append(code);
      at += match[0].length;
      continue;
    }
    if (!inLink) {
      // A picture is written as a link here. Its paragraph shows it.
      if ((char === '[' || (char === '!' && next === '[')) && (match = NAMED_LINK.exec(rest)) && mayOpen(match[2])) {
        flush();
        const link = anchor(match[2]);
        inline(match[1] || match[2], link, true);
        into.append(link);
        at += match[0].length;
        continue;
      }
      const url = char === '<' ? (POINTED_LINK.exec(rest) || [])[1] : /h/i.test(char) && !word(before) ? bareUrl(rest) : null;
      if (url) {
        flush();
        const link = anchor(url);
        link.textContent = url;
        into.append(link);
        at += url.length + (char === '<' ? 2 : 0);
        continue;
      }
    }
    if ((char === '*' || char === '_') && next === char) {
      let end = text.indexOf(char + char, at + 2);
      // Of three in a row, the last two close.
      while (end !== -1 && text[end + 2] === char) end++;
      const inner = end === -1 ? '' : text.slice(at + 2, end);
      const apart = char === '*' || (!word(before) && !word(text[end + 2]));
      if (tight(inner) && apart) {
        wrap('strong', inner, 2);
        continue;
      }
    }
    if (char === '~' && next === '~') {
      const end = text.indexOf('~~', at + 2);
      const inner = end === -1 ? '' : text.slice(at + 2, end);
      if (tight(inner)) {
        wrap('s', inner, 2);
        continue;
      }
    }
    if (char === '*' || char === '_') {
      // The next one that stands alone closes: two together belong to
      // what is bold inside.
      let end = at + 1;
      for (;;) {
        end = text.indexOf(char, end);
        if (end === -1 || text[end + 1] !== char) break;
        const close = text.indexOf(char + char, end + 2);
        if (close === -1) {
          end = -1;
          break;
        }
        end = close + 2;
      }
      const inner = end === -1 ? '' : text.slice(at + 1, end);
      const apart = char === '*' || (!word(before) && !word(text[end + 1]));
      if (tight(inner) && apart) {
        wrap('em', inner, 1);
        continue;
      }
    }
    plain += char;
    at++;
  }
  flush();
}

// ---------------------------------------------------------------------------
// Math. A formula is written between dollar signs, `$x^2$` in a line of
// text and `$$x^2$$` on a line of its own, or the way LaTeX has it,
// between `\(` and `\)` and between `\[` and `\]`. What counts as one
// is what counts in the app, where pulldown-cmark reads it: the dollar
// sign that opens is followed by something, the one that closes follows
// something, and the braces between them pair up. And as there, a formula
// in a line of text stands apart, with no letter or digit right before it
// or right after: a dollar sign is more often money, or the name of a
// variable in a shell.
//
// Between dollar signs it may be LaTeX or Typst, and `typst.js` tells
// which and turns Typst into LaTeX. Typst has its own way of writing a
// formula on lines of its own, with a space inside each dollar sign as in
// `$ x^2 $`, and that is read too where it is all there is on its lines.
//
// KaTeX draws it, and is fetched when the first formula turns up, as is
// what reads Typst. Until then, and if it cannot be typeset, the formula
// is shown as written.

/** The longest formula that is typeset, as in the app. */
const LONGEST_FORMULA = 4000;

/** Where what closes the math opened before `from` begins in `rest`, or -1. */
function closesMath(rest, from, display) {
  let depth = 0;
  for (let at = from; at < rest.length; at++) {
    const char = rest[at];
    if (char === '\\') at++;
    else if (char === '{') depth++;
    else if (char === '}') {
      if (--depth < 0) return -1;
    } else if (char === '$' && depth === 0) {
      return !display || rest[at + 1] === '$' ? at : -1;
    } else if (char === '\n' && /^[ \t]*\n/.test(rest.slice(at + 1))) {
      return -1;
    }
  }
  return -1;
}

/** Whether neither a letter nor a digit touches `text` from `start` to `end`. */
function standsApart(text, start, end) {
  const word = (char) => /[\p{L}\p{N}]/u.test(char || '');
  return !word(text[start - 1]) && !word(text[end]);
}

/** The formula that `text` has at `at`, if it has one there. */
function mathAt(text, at) {
  const rest = text.slice(at);
  const latex = /^\\\(([\s\S]*?)\\\)|^\\\[([\s\S]*?)\\\]/.exec(rest);
  if (latex) {
    const display = latex[2] !== undefined;
    const inner = display ? latex[2] : latex[1];
    const tex = inner.trim();
    if (!tex || tex.includes('$') || /\n[ \t]*\n/.test(inner)) return null;
    if (!display && !standsApart(text, at, at + latex[0].length)) return null;
    // Written with dollar signs it has to be a formula too.
    if (closesMath(`${tex}$`, 0, false) !== tex.length) return null;
    // Between these it is LaTeX, whatever it looks like.
    return { tex, display, length: latex[0].length, latex: true };
  }
  if (rest[0] !== '$') return null;
  if (rest[1] === '$') {
    const end = closesMath(rest, 2, true);
    if (end === -1 || !rest.slice(2, end).trim()) return null;
    return { tex: rest.slice(2, end), display: true, length: end + 2 };
  }
  if (!rest[1] || /\s/.test(rest[1])) return null;
  const end = closesMath(rest, 1, false);
  if (end === -1 || /\s/.test(rest[end - 1])) return null;
  if (!standsApart(text, at, at + end + 1)) return null;
  return { tex: rest.slice(1, end), display: false, length: end + 1 };
}

/** Whether `text` opens math that it does not close. */
function leavesMathOpen(text) {
  for (let at = 0; at < text.length; at++) {
    const char = text[at];
    const next = text[at + 1];
    let match;
    if (char === '`' && (match = CODE.exec(text.slice(at)))) {
      at += match[0].length - 1;
    } else if (char === '$' || (char === '\\' && (next === '(' || next === '['))) {
      const math = mathAt(text, at);
      if (math) at += math.length - 1;
      else if (char === '\\' || (next && !/\s/.test(next))) return true;
    } else if (char === '\\') {
      at++;
    }
  }
  return false;
}

/** Fetches a script of ours, once. */
function fetchScript(path) {
  return new Promise((resolve, reject) => {
    const script = el('script');
    script.src = path;
    script.addEventListener('load', resolve);
    script.addEventListener('error', () => reject(new Error(`${path} could not be fetched`)));
    document.head.append(script);
  });
}

const KATEX = '/vendor/katex-0.19.6';
let katexFetched;

/** KaTeX, fetched the first time it is asked for. */
function fetchKatex() {
  if (!katexFetched) {
    const style = el('link');
    style.rel = 'stylesheet';
    style.href = `${KATEX}/katex.min.css`;
    document.head.append(style);
    katexFetched = fetchScript(`${KATEX}/katex.min.js`);
  }
  return katexFetched;
}

/** Keeps the chat at its end, if it was there, over a change that makes it taller. */
function atEndOver(change) {
  const timeline = $('timeline');
  const atEnd = timeline.scrollHeight - timeline.scrollTop - timeline.clientHeight < 80;
  change();
  if (atEnd) timeline.scrollTop = timeline.scrollHeight;
}

/** The page's own files are asked for by addresses that change with them, as its script was. */
const VERSION = document.currentScript ? new URL(document.currentScript.src).search : '';
let typstFetched;

/** What reads Typst, fetched the first time it is asked for: the names Typst has for symbols. */
function fetchTypst() {
  typstFetched ||= Promise.all([
    fetchScript(`/typst.js${VERSION}`),
    fetch(`/typst-symbols.txt${VERSION}`).then((response) => {
      if (!response.ok) throw new Error('The names of the symbols could not be fetched');
      return response.text();
    }),
  ]).then(([, written]) => typst.readSymbols(written));
  return typstFetched;
}

/**
 * The formula written the way Typst has one on lines of its own that
 * begins on line `at` of `lines`, as one between two dollar signs at each
 * end, and the line it ends on. Null if there is none. `goesOn` says
 * whether a line is still part of the paragraph.
 */
function linesOfTypst(lines, at, goesOn) {
  const opening = lines[at].trim();
  if (opening !== '$' && !opening.startsWith('$ ')) return null;
  let whole = '';
  for (let last = at; last === at || goesOn(last); last++) {
    const closing = lines[last].trim();
    if (last > at) whole += '\n';
    whole += lines[last];
    // The dollar sign that closes is another than the one that opened.
    const closes = last > at ? closing === '$' || closing.endsWith(' $') : closing.endsWith(' $') && closing.length > 2;
    if (closes) {
      const inner = whole.trim().slice(1, -1).trim();
      if (!inner || inner.includes('$') || closesMath(`${inner}$`, 0, false) !== inner.length) return null;
      return { math: `$$${inner}$$`, last };
    }
  }
  return null;
}

/**
 * A formula: as it was written, until KaTeX has drawn it. `latex` says
 * that it is LaTeX for sure. Otherwise it is Typst unless it looks like
 * LaTeX.
 */
function formula(tex, display, latex = false) {
  const shown = el('span', display ? 'math display' : 'math');
  const written = el('code');
  written.textContent = display ? `$$${tex}$$` : `$${tex}$`;
  shown.append(written);
  if (tex.length > LONGEST_FORMULA) return shown;
  Promise.all([fetchKatex(), latex ? null : fetchTypst()]).then(([, symbols]) => {
    const drawn = el('span');
    try {
      const asLatex = symbols && !typst.looksLikeLatex(tex) ? typst.toLatex(tex, symbols) : tex;
      if (asLatex.length > LONGEST_FORMULA) throw new Error('it is too long');
      // The formula is somebody else's to write: nothing in it may
      // lead anywhere or fetch anything, and it is held to a size.
      window.katex.render(asLatex, drawn, {
        displayMode: display,
        throwOnError: true,
        trust: false,
        strict: 'ignore',
        maxSize: 50,
        maxExpand: 500,
      });
    } catch (error) {
      const why = el('span', 'why');
      why.textContent = `Not shown as math: ${notMath(error)}`;
      // Under the text the formula is in, and not in the middle of it.
      const under = (!display && shown.closest('p, .md-heading')) || shown;
      const said = under.lastElementChild;
      if (said && said.className === 'why' && said.textContent === why.textContent) return;
      atEndOver(() => under.append(why));
      return;
    }
    shown.title = tex;
    atEndOver(() => shown.replaceChildren(drawn));
  }, () => {});
  return shown;
}

/** Why KaTeX turned a formula down, in fewer of its own words. */
function notMath(error) {
  const message = error.rawMessage || error.message;
  const unknown = /^Undefined control sequence: (.+)$/.exec(message);
  return unknown ? `${unknown[1]} is not a command` : message;
}

// ---------------------------------------------------------------------------
// Code in colours. The word after the three backticks that open code
// says what language it is in. highlight.js reads it, and is fetched when
// the first such code turns up. What it makes of the code is HTML, which
// is read apart from the page and built again here, piece by piece, as
// everything else in a message is.

const HIGHLIGHT = '/vendor/highlight-11.13.0';
/** The longest code that is coloured, as in the app. */
const LONGEST_COLOURED = 20000;
let highlightFetched;

function fetchHighlight() {
  highlightFetched ||= fetchScript(`${HIGHLIGHT}/highlight.min.js`);
  return highlightFetched;
}

/** Puts what highlight.js made of some code into `into`: text, and spans that say what the text is. */
function rebuild(from, into) {
  for (const node of from.childNodes) {
    if (node.nodeType === Node.TEXT_NODE) {
      into.append(node.textContent);
    } else if (node.nodeType === Node.ELEMENT_NODE) {
      const kinds = [...node.classList].filter((kind) => /^[a-z_-]+$/.test(kind));
      const span = el('span', kinds.join(' '));
      rebuild(node, span);
      into.append(span);
    }
  }
}

/** The language named after the backticks. The word may have more after it, as in `rust,ignore`. */
function named(language) {
  return language.split(/[\s,{]+/).find(Boolean) || '';
}

/** Colours the `code` shown in `inner`, if `language` is one highlight.js knows. */
function colour(inner, code, language) {
  const word = named(language).replace(/^\./, '').toLowerCase();
  if (!word || code.length > LONGEST_COLOURED) return;
  fetchHighlight().then(() => {
    const hljs = window.hljs;
    if (!hljs.getLanguage(word)) return;
    let html;
    try {
      html = hljs.highlight(code, { language: word, ignoreIllegals: true }).value;
    } catch {
      return;
    }
    const read = new DOMParser().parseFromString(`<pre>${html}</pre>`, 'text/html').querySelector('pre');
    const coloured = document.createDocumentFragment();
    rebuild(read, coloured);
    // Only if nothing of the code went missing on the way.
    if (coloured.textContent === code) inner.replaceChildren(coloured);
  }, () => {});
}

const FENCE = /^ {0,3}(`{3,}|~{3,})(.*)$/;
const HEADING = /^ {0,3}(#{1,6})[ \t]+(.*?)(?:[ \t]+#+)?[ \t]*$/;
const RULE = /^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/;
const QUOTE = /^ {0,3}>[ \t]?(.*)$/;
const ITEM = /^( {0,3})([-*+]|\d{1,9}[.)])[ \t]+(.*)$/;
/** How deep quotes and lists go before the rest is shown as written. */
const DEEPEST = 6;

function opensFence(line) {
  const match = FENCE.exec(line);
  return match && !(match[1][0] === '`' && match[2].includes('`')) ? match : null;
}

function leading(line) {
  return line.length - line.trimStart().length;
}

/** Code on lines of its own, as it was written, with a button that copies it, and coloured if it says what language it is in. */
function codeBlock(code, language = '') {
  const block = el('div', 'code');
  const pre = el('pre');
  const inner = el('code');
  inner.textContent = code;
  colour(inner, code, language);
  pre.append(inner);
  const copy = el('button', 'copy');
  copy.type = 'button';
  const say = (drawn, words) => {
    copy.innerHTML = icon(drawn);
    copy.title = words;
    copy.setAttribute('aria-label', words);
  };
  say('copy', 'Copy code');
  copy.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(code);
      say('check', 'Copied');
    } catch {
      say('copy', 'Not copied');
    }
    setTimeout(() => say('copy', 'Copy code'), 2000);
  });
  // Beside the code and not over it, with the language as it was named.
  const corner = el('div', 'corner');
  const label = el('span');
  label.textContent = named(language).slice(0, 20);
  corner.append(label, copy);
  block.append(pre, corner);
  return block;
}

/**
 * Puts the blocks that `lines` make up into `into`. `marked` says that the
 * first line had the mark of a list before it, and so is not a line with
 * nothing else on it.
 */
function blocks(lines, into, depth = 0, marked = false) {
  let at = 0;
  const blank = (line) => !line.trim();
  const starts = (line) => opensFence(line) || HEADING.test(line) || RULE.test(line) || QUOTE.test(line) || ITEM.test(line);
  while (at < lines.length) {
    const line = lines[at];
    let match;
    if (blank(line)) {
      at++;
    } else if (depth < DEEPEST && (match = opensFence(line))) {
      const close = new RegExp(`^ {0,3}${match[1][0]}{${match[1].length},}[ \\t]*$`);
      const code = [];
      at++;
      while (at < lines.length && !close.test(lines[at])) code.push(lines[at++]);
      at++;
      into.append(codeBlock(code.join('\n'), match[2].trim()));
    } else if (depth < DEEPEST && (match = HEADING.exec(line))) {
      const heading = el('div', `md-heading h${Math.min(match[1].length, 3)}`);
      heading.setAttribute('role', 'heading');
      heading.setAttribute('aria-level', match[1].length);
      inline(match[2], heading);
      into.append(heading);
      at++;
    } else if (depth < DEEPEST && RULE.test(line)) {
      into.append(el('hr'));
      at++;
    } else if (depth < DEEPEST && QUOTE.test(line)) {
      const quoted = [];
      const first = at === 0;
      while (at < lines.length && (match = QUOTE.exec(lines[at]))) {
        quoted.push(match[1]);
        at++;
      }
      const quote = el('blockquote');
      blocks(quoted, quote, depth + 1, marked && first);
      into.append(quote);
    } else if (depth < DEEPEST && (match = ITEM.exec(line))) {
      const numbered = /\d/.test(match[2]);
      const list = el(numbered ? 'ol' : 'ul');
      if (numbered) list.start = parseInt(match[2], 10);
      while (at < lines.length && (match = ITEM.exec(lines[at])) && /\d/.test(match[2]) === numbered) {
        // What is set in as far as the item's text belongs to the item.
        const indent = match[1].length + match[2].length + 1;
        const item = [match[3]];
        at++;
        while (at < lines.length) {
          let ahead = at;
          while (ahead < lines.length && blank(lines[ahead])) ahead++;
          if (ahead === lines.length || leading(lines[ahead]) < indent) break;
          for (; at <= ahead; at++) item.push(lines[at].slice(indent));
        }
        const entry = el('li');
        blocks(item, entry, depth + 1, true);
        list.append(entry);
        let ahead = at;
        while (ahead < lines.length && blank(lines[ahead])) ahead++;
        if (ahead < lines.length && ITEM.test(lines[ahead])) at = ahead;
      }
      into.append(list);
    } else {
      const paragraph = el('p');
      let first = true;
      do {
        // A formula on a line of its own has ended its line already.
        const ended = paragraph.lastChild instanceof Element && paragraph.lastChild.classList.contains('display');
        if (!first && !ended) paragraph.append(el('br'));
        first = false;
        const goesOn = (next) => next < lines.length && !blank(lines[next]) && (depth >= DEEPEST || !starts(lines[next]));
        let piece = lines[at].trim();
        const typstLines = marked && at === 0 ? null : linesOfTypst(lines, at, goesOn);
        // A formula may take several lines, which are then read as one.
        if (typstLines) {
          piece = typstLines.math;
          at = typstLines.last;
        } else if (leavesMathOpen(piece)) {
          let joined = piece;
          for (let next = at + 1; goesOn(next); next++) {
            joined += `\n${lines[next].trim()}`;
            if (!leavesMathOpen(joined)) {
              piece = joined;
              at = next;
              break;
            }
          }
        }
        inline(piece, paragraph);
        at++;
      } while (at < lines.length && !blank(lines[at]) && (depth >= DEEPEST || !starts(lines[at])));
      into.append(paragraph);
      // The pictures it links to, each once, under it.
      const pictures = [...paragraph.querySelectorAll('a')].map((link) => link.getAttribute('href')).filter(isPictureAddress);
      for (const url of new Set(pictures)) into.append(linkedPicture(url));
    }
  }
}

/** A message, drawn. */
function markdown(text) {
  const drawn = document.createDocumentFragment();
  blocks(text.replace(/\r\n?/g, '\n').split('\n'), drawn);
  return drawn;
}

// ---------------------------------------------------------------------------
// Files. They go from one computer to the other and never by way of the
// server, as in the app: the control channel says a file's name and size,
// whoever wants it asks for it there, and its bytes come in pieces on the
// "files" channel, each piece headed by the number of the file.

/** The number of the file, in front of every piece: 8 bytes, big end first. */
const PIECE_HEADER = 8;
/** Bytes of a file in one message, which with the header makes 16 KiB. */
const PIECE = 16 * 1024 - PIECE_HEADER;
/** How much may wait in a channel before the sender pauses. */
const WAITING_AT_MOST = 1024 * 1024;
/** The largest picture that is fetched without being asked for. */
const SHOWN_UNASKED_AT_MOST = 25 * 1024 * 1024;
/** Pieces are put together into one this large while a file arrives. */
const GATHERED = 8 * 1024 * 1024;
const MAX_FILE_NAME = 120;
/** The most files one person may have on offer, so that nobody fills the page. */
const MAX_OFFERS = 500;
/** What is shown as a picture, going by its name, and what it is opened as. */
const PICTURES = { png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', gif: 'image/gif', webp: 'image/webp', bmp: 'image/bmp' };

const files = {
  nextId: 1,
  /** What we share, by its number. */
  offered: new Map(),
  /** The addresses made for files that are here, to let go of on leaving. */
  urls: new Set(),
};

/**
 * A name for a file from someone else that every system accepts: no
 * folders, no characters with a meaning of their own, none of the names
 * Windows keeps for devices. The app's rule.
 */
function safeName(name) {
  const last = String(name).split(/[/\\]/).pop();
  const cleaned = [...last]
    .filter((char) => !/\p{Cc}/u.test(char))
    .map((char) => ('<>:"|?*'.includes(char) ? '_' : char))
    .slice(0, MAX_FILE_NAME)
    .join('')
    .trim()
    .replace(/[. ]+$/, '');
  if (!cleaned || /^\.+$/.test(cleaned)) return 'file';
  return /^(?:con|prn|aux|nul|com\d|lpt\d)$/i.test(cleaned.split('.')[0]) ? `_${cleaned}` : cleaned;
}

/** The type a file is handed to the browser as: a picture's, or none that it acts on. */
function typeOf(name) {
  const ending = name.includes('.') ? name.split('.').pop().toLowerCase() : '';
  return PICTURES[ending] || 'application/octet-stream';
}

function isPicture(name) {
  return typeOf(name).startsWith('image/');
}

function fileSize(bytes) {
  if (bytes < 1000) return `${bytes} B`;
  const units = ['kB', 'MB', 'GB', 'TB'];
  let size = bytes;
  let unit = -1;
  do {
    size /= 1000;
    unit++;
  } while (size >= 1000 && unit < units.length - 1);
  return `${size.toFixed(1)} ${units[unit]}`;
}

function addressOf(blob) {
  const url = URL.createObjectURL(blob);
  files.urls.add(url);
  return url;
}

/** Puts a file in the timeline, and returns what is known of it. */
function showFile(from, info, peer) {
  const body = el('div', 'file');
  const picture = el('a', 'picture');
  picture.target = '_blank';
  picture.hidden = true;
  const card = el('div', 'file-card');
  const about = el('div', 'about');
  const name = el('div', 'name');
  name.textContent = info.name;
  name.title = info.name;
  const detail = el('div', 'detail');
  about.append(name, detail);
  const action = el('span', 'action');
  const meter = el('progress');
  meter.hidden = true;
  card.append(about, action, meter);
  body.append(picture, card);
  const offer = {
    ...info,
    peer,
    state: peer ? 'offered' : 'ours',
    received: 0,
    parts: [],
    waiting: [],
    waitingBytes: 0,
    url: null,
    save: false,
    problem: null,
    drawn: 0,
    cells: { picture, detail, action, meter },
  };
  post(from, peer ? peer.id : null, body);
  drawFile(offer);
  return offer;
}

/** Shows how far a file has come, and what can be done with it. */
function drawFile(offer) {
  const { picture, detail, action, meter } = offer.cells;
  const size = fileSize(offer.size);
  const button = (label, onClick) => {
    const made = el('button');
    made.type = 'button';
    made.textContent = label;
    made.setAttribute('aria-label', `${label} ${offer.name}`);
    made.addEventListener('click', onClick);
    return made;
  };
  detail.classList.toggle('warn', offer.state === 'failed');
  meter.hidden = offer.state !== 'fetching';
  action.replaceChildren();
  switch (offer.state) {
    case 'ours':
      detail.textContent = `${size} · shared from this browser`;
      break;
    case 'offered':
      detail.textContent = size;
      action.append(button('Download', () => fetchFile(offer, true)));
      break;
    case 'fetching':
      detail.textContent = `${fileSize(offer.received)} of ${size}`;
      meter.max = Math.max(1, offer.size);
      meter.value = offer.received;
      break;
    case 'here': {
      detail.textContent = size;
      const save = el('a', 'button');
      save.href = offer.url;
      save.download = offer.name;
      save.textContent = 'Save';
      save.setAttribute('aria-label', `Save ${offer.name}`);
      action.append(save);
      break;
    }
    case 'failed':
      detail.textContent = `Could not be fetched: ${offer.problem}`;
      action.append(button('Try again', () => fetchFile(offer, offer.save)));
      break;
    case 'gone':
      detail.textContent = `${size} · ${offer.problem}`;
      break;
  }
  if (offer.url && isPicture(offer.name) && picture.hidden) {
    const image = el('img');
    image.alt = offer.name;
    image.src = offer.url;
    // What is no picture after all, whatever its name says, is not shown.
    image.addEventListener('error', () => { picture.hidden = true; });
    image.addEventListener('load', () => keepAtEnd(image));
    picture.href = offer.url;
    picture.title = `Open ${offer.name}`;
    picture.replaceChildren(image);
    picture.hidden = false;
  }
}

/** Tells the room of files of ours, for whoever wants them to fetch. */
function shareFiles(list) {
  if (!call.joined) return;
  for (const file of list) {
    const info = { id: files.nextId++, name: safeName(file.name), size: file.size };
    files.offered.set(info.id, file);
    const sent = broadcast({ file: info });
    const offer = showFile(call.myName, info, null);
    if (isPicture(info.name)) {
      offer.url = addressOf(new Blob([file], { type: typeOf(info.name) }));
      drawFile(offer);
    }
    if (sent === 0) log(call.peers.size ? 'Nobody is connected yet, so nobody can fetch that' : 'Nobody else is here to fetch that');
  }
}

/** A peer says it shares a file. */
function onOffer(peer, value) {
  const whole = (number) => Number.isSafeInteger(number) && number >= 0;
  if (!value || typeof value !== 'object' || typeof value.name !== 'string') return;
  if (!whole(value.id) || !whole(value.size)) return;
  if (peer.offers.has(value.id) || peer.offers.size >= MAX_OFFERS) return;
  const info = { id: value.id, name: safeName(value.name), size: value.size };
  const offer = showFile(peer.name, info, peer);
  peer.offers.set(info.id, offer);
  if (isPicture(info.name) && info.size <= SHOWN_UNASKED_AT_MOST) fetchFile(offer, false);
}

/** Asks for a file that was offered. With `save`, it is saved when it is here. */
function fetchFile(offer, save) {
  if (offer.state !== 'offered' && offer.state !== 'failed') return;
  offer.save = save;
  offer.received = 0;
  offer.parts = [];
  offer.waiting = [];
  offer.waitingBytes = 0;
  offer.state = 'fetching';
  if (offer.size === 0) {
    // Nothing will come for it.
    fileArrived(offer);
  } else if (!sendTo(offer.peer, { fetch: offer.id })) {
    fileFailed(offer, 'there is no connection to whoever shared it');
  } else {
    drawFile(offer);
  }
}

/** A piece of a file arrived from a peer. */
function onPiece(peer, data) {
  if (!(data instanceof ArrayBuffer) || data.byteLength <= PIECE_HEADER) return;
  const number = new DataView(data).getBigUint64(0);
  if (number > BigInt(Number.MAX_SAFE_INTEGER)) return;
  const offer = peer.offers.get(Number(number));
  // Not asked for, or given up on.
  if (!offer || offer.state !== 'fetching') return;
  const bytes = new Uint8Array(data, PIECE_HEADER);
  if (offer.received + bytes.length > offer.size) {
    fileFailed(offer, 'more arrived than the file was said to hold');
    return;
  }
  offer.waiting.push(bytes);
  offer.waitingBytes += bytes.length;
  offer.received += bytes.length;
  if (offer.waitingBytes >= GATHERED) {
    // One large piece, which the browser may keep out of memory.
    offer.parts.push(new Blob(offer.waiting));
    offer.waiting = [];
    offer.waitingBytes = 0;
  }
  if (offer.received === offer.size) {
    fileArrived(offer);
  } else if (performance.now() - offer.drawn > 100) {
    offer.drawn = performance.now();
    drawFile(offer);
  }
}

/** The whole file is here. */
function fileArrived(offer) {
  const blob = new Blob([...offer.parts, ...offer.waiting], { type: typeOf(offer.name) });
  offer.parts = [];
  offer.waiting = [];
  offer.url = addressOf(blob);
  offer.state = 'here';
  drawFile(offer);
  if (offer.save) offer.cells.action.querySelector('a').click();
}

function fileFailed(offer, problem) {
  offer.parts = [];
  offer.waiting = [];
  offer.problem = problem;
  offer.state = 'failed';
  drawFile(offer);
}

/** The peer cannot send a file we asked for after all. */
function onGone(peer, id) {
  const offer = peer.offers.get(id);
  if (offer && offer.state === 'fetching') fileFailed(offer, 'it is no longer where it was shared from');
}

/** A peer left: what it offered cannot be fetched any more. */
function filesLeftWith(peer) {
  for (const offer of peer.offers.values()) {
    if (offer.state === 'here') continue;
    offer.parts = [];
    offer.waiting = [];
    offer.problem = offer.state === 'fetching' ? 'they left before it was all here' : 'whoever shared it has left';
    offer.state = 'gone';
    drawFile(offer);
  }
  peer.offers.clear();
}

/** Lets go of every file, on leaving the room. */
function forgetFiles() {
  for (const url of files.urls) URL.revokeObjectURL(url);
  files.urls.clear();
  files.offered.clear();
}

/** A peer asks for a file of ours. Only what we offered is ever read. */
function onFetch(peer, id) {
  const file = files.offered.get(id);
  const gone = () => sendTo(peer, { gone: id });
  if (!file || peer.files.readyState !== 'open') {
    gone();
    return;
  }
  sendFile(peer.files, id, file).catch((err) => {
    console.warn(`cannot send ${file.name} to ${peer.name}`, err);
    gone();
  });
}

/**
 * Sends `file` down `channel`, piece by piece, at the pace the channel
 * takes it. Stops without a word when the channel closes: then there is
 * nobody to tell.
 */
async function sendFile(channel, id, file) {
  const read = 64 * PIECE;
  for (let at = 0; at < file.size; at += read) {
    const bytes = new Uint8Array(await file.slice(at, at + read).arrayBuffer());
    for (let from = 0; from < bytes.length; from += PIECE) {
      if (channel.bufferedAmount > WAITING_AT_MOST) await drained(channel);
      if (channel.readyState !== 'open') return;
      const piece = new Uint8Array(PIECE_HEADER + Math.min(PIECE, bytes.length - from));
      new DataView(piece.buffer).setBigUint64(0, BigInt(id));
      piece.set(bytes.subarray(from, from + PIECE), PIECE_HEADER);
      channel.send(piece);
    }
  }
}

/** Waits until most of what waits in `channel` has gone, or it has closed. */
function drained(channel) {
  return new Promise((resolve) => {
    channel.bufferedAmountLowThreshold = WAITING_AT_MOST / 4;
    const done = () => {
      channel.removeEventListener('bufferedamountlow', done);
      channel.removeEventListener('close', done);
      resolve();
    };
    channel.addEventListener('bufferedamountlow', done);
    channel.addEventListener('close', done);
  });
}

$('attach').addEventListener('click', () => $('attachments').click());
$('attachments').addEventListener('change', () => {
  shareFiles([...$('attachments').files]);
  $('attachments').value = '';
});

// A picture that was copied is shared by pasting it where messages are written.
$('message').addEventListener('paste', (event) => {
  const pasted = [...(event.clipboardData ? event.clipboardData.files : [])];
  if (!pasted.length) return;
  event.preventDefault();
  shareFiles(pasted);
});

// Files dropped on the page are shared with the room; a folder is not a
// file. Outside a room they are kept from replacing the page.
const carriesFiles = (event) => event.dataTransfer && [...event.dataTransfer.types].includes('Files');
window.addEventListener('dragover', (event) => {
  if (!carriesFiles(event)) return;
  event.preventDefault();
  event.dataTransfer.dropEffect = call.joined ? 'copy' : 'none';
  $('room-view').classList.toggle('dropping', call.joined);
});
window.addEventListener('dragleave', (event) => {
  if (!event.relatedTarget) $('room-view').classList.remove('dropping');
});
window.addEventListener('drop', (event) => {
  if (!carriesFiles(event)) return;
  event.preventDefault();
  $('room-view').classList.remove('dropping');
  const dropped = [...event.dataTransfer.items]
    .filter((item) => item.kind === 'file' && !(item.webkitGetAsEntry && item.webkitGetAsEntry()?.isDirectory))
    .map((item) => item.getAsFile())
    .filter(Boolean);
  shareFiles(dropped);
});

// Tabs, in a narrow window.
function setTab(tab) {
  $('room-view').dataset.tab = tab;
  for (const button of document.querySelectorAll('.tabs button')) {
    button.setAttribute('aria-selected', String(button.dataset.tab === tab));
  }
  if (tab === 'chat') {
    clearUnread();
    $('timeline').scrollTop = $('timeline').scrollHeight;
  }
}

for (const button of document.querySelectorAll('.tabs button')) {
  button.addEventListener('click', () => setTab(button.dataset.tab));
}

// ---------------------------------------------------------------------------
// Drawing the room.

function buildRow(peer) {
  const row = document.createElement('div');
  row.className = 'peer';
  const cell = (className) => {
    const span = document.createElement('span');
    span.className = className;
    row.append(span);
    return span;
  };
  peer.cells = {
    dot: cell('dot'),
    name: cell('name'),
    status: cell('status'),
  };
  cell('break');
  Object.assign(peer.cells, {
    route: cell('detail col-route'),
    delay: cell('detail num col-delay'),
    loss: cell('detail num col-loss'),
    jitter: cell('detail num col-jitter'),
    recv: cell('detail num col-recv'),
    screen: cell('detail screen col-screen'),
  });
  const vol = cell('vol');
  const slider = document.createElement('input');
  slider.type = 'range';
  slider.min = 0;
  slider.max = 100;
  slider.value = Math.round(peer.audio.volume * 100);
  slider.setAttribute('aria-label', `Volume of ${peer.name}`);
  const output = document.createElement('output');
  output.textContent = `${slider.value}%`;
  slider.addEventListener('input', () => {
    peer.audio.volume = slider.value / 100;
    output.textContent = `${slider.value}%`;
    settings.volumes[peer.name] = peer.audio.volume;
    saveSettings();
  });
  vol.append(slider, output);
  peer.cells.name.textContent = peer.name;
  peer.cells.name.title = peer.name;
  peer.row = row;
  $('peers').append(row);
}

function speaking(peer, now) {
  return now - peer.lastLoud < SPEAKING_HOLD_MS;
}

function statusOf(peer, now) {
  switch (peer.state) {
    case 'new':
    case 'connecting':
      return ['Connecting…', 'quiet'];
    case 'disconnected':
      return ['Connection lost', 'warn'];
    case 'failed':
      return ['Unreachable', 'warn'];
    case 'closed':
      return ['Closed', 'quiet'];
  }
  if (peer.muted) return ['Muted', 'warn'];
  if (speaking(peer, now)) return ['Speaking', ''];
  return ['Idle', 'quiet'];
}

function setText(element, text) {
  if (element.textContent !== text) element.textContent = text;
}

function renderPeer(peer, now) {
  const connected = peer.state === 'connected';
  const [status, tone] = statusOf(peer, now);
  setText(peer.cells.status, status);
  peer.cells.status.className = `status ${tone}`;
  peer.row.classList.toggle('away', !connected);
  peer.cells.dot.className = `dot${connected && !peer.muted && speaking(peer, now) ? ' speaking' : ''}${peer.muted ? ' muted' : ''}${connected ? '' : ' away'}`;

  const stats = connected ? peer.stats : {};
  const number = (value, digits, unit) => (typeof value === 'number' ? `${value.toFixed(digits)}${unit}` : '–');
  setText(peer.cells.route, stats.route || '–');
  setText(peer.cells.delay, number(stats.delayMs, 0, ' ms'));
  setText(peer.cells.loss, number(stats.lossPercent, 1, '%'));
  setText(peer.cells.jitter, number(stats.jitterMs, 0, ' ms'));
  setText(peer.cells.recv, number(stats.receivingKbps, 0, ' kbps'));
  for (const key of ['route', 'delay', 'loss', 'jitter', 'recv']) {
    peer.cells[key].classList.toggle('none', peer.cells[key].textContent === '–');
  }
  setText(peer.cells.screen, peer.sharing ? 'Sharing' : '–');
  peer.cells.screen.classList.toggle('on', !!peer.sharing);
  peer.cells.screen.classList.toggle('none', !peer.sharing);
  peer.cells.screen.title = peer.sharing ? 'Screens are watched in the app' : '';
}

function renderMe() {
  $('mute').innerHTML = call.muted ? `${icon('mic-off')} Unmute` : `${icon('mic')} Mute`;
  $('mute').setAttribute('aria-pressed', String(call.muted));
  $('deafen').innerHTML = call.deafened ? `${icon('speaker-off')} Undeafen` : `${icon('speaker')} Deafen`;
  $('deafen').setAttribute('aria-pressed', String(call.deafened));
  setText($('me-mode'), mic.live ? 'Open mic' : 'No microphone');
}

function render() {
  if (!call.joined) return;
  const now = performance.now();
  const peers = [...call.peers.values()];
  const connected = peers.filter((peer) => peer.state === 'connected').length;
  for (const peer of peers) renderPeer(peer, now);
  $('alone').hidden = peers.length > 0;
  const people = peers.length + 1;
  const summary = peers.length
    ? `${people} in the room, ${connected} of ${peers.length} connected`
    : 'Only you';
  setText($('people-summary'), summary);
  setText($('room-summary'), summary);
  setText($('fact-people'), String(people));
  setText($('fact-status'), call.ws && call.ws.readyState === WebSocket.OPEN ? 'Connected' : 'Connecting…');
  const seconds = Math.floor((Date.now() - call.joinedAt) / 1000);
  const pad = (n) => String(n).padStart(2, '0');
  setText($('fact-time'), `${pad(Math.floor(seconds / 3600))}:${pad(Math.floor(seconds / 60) % 60)}:${pad(seconds % 60)}`);
  const sending = peers.map((peer) => peer.stats.sendingKbps).filter((kbps) => typeof kbps === 'number');
  setText($('me-sending'), sending.length && !call.muted ? `${Math.round(Math.max(...sending))} kbps` : '–');
  renderMe();
  if (!unread) document.title = `${call.room} · flowerchat`;
}

// Levels: the meters and who is speaking, a few times a second.
setInterval(() => {
  const db = mic.level ? mic.level.db() : -Infinity;
  const width = meterWidth(db);
  $('mic-meter').style.width = width;
  $('me-meter').style.width = call.muted ? '0%' : width;
  if (!call.joined) return;
  const now = performance.now();
  for (const peer of call.peers.values()) {
    if (peer.level && peer.level.db() > SPEAKING_ABOVE_DB) peer.lastLoud = now;
    renderPeer(peer, now);
  }
}, 80);

// The rest, once a second.
setInterval(() => {
  if (!call.joined) return;
  for (const peer of call.peers.values()) measure(peer);
  render();
}, 1000);

/** Route, delay, loss, jitter and bitrates of a connection, as the app shows them. */
async function measure(peer) {
  let report;
  try {
    report = await peer.pc.getStats();
  } catch {
    return;
  }
  const now = performance.now();
  let inbound = null;
  let outbound = null;
  let pair = null;
  let selectedPairId = null;
  let remoteInbound = null;
  for (const stat of report.values()) {
    if (stat.type === 'inbound-rtp' && stat.kind === 'audio'
        && (!peer.voiceMid || !stat.mid || stat.mid === peer.voiceMid) && !inbound) inbound = stat;
    if (stat.type === 'outbound-rtp' && stat.kind === 'audio' && !outbound) outbound = stat;
    if (stat.type === 'remote-inbound-rtp' && stat.kind === 'audio') remoteInbound = stat;
    if (stat.type === 'transport' && stat.selectedCandidatePairId) selectedPairId = stat.selectedCandidatePairId;
    if (stat.type === 'candidate-pair' && stat.selected) pair = stat;
  }
  if (selectedPairId) pair = report.get(selectedPairId) || pair;
  if (!pair) {
    for (const stat of report.values()) {
      if (stat.type === 'candidate-pair' && stat.nominated && stat.state === 'succeeded') pair = stat;
    }
  }

  const stats = {};
  if (pair) {
    const local = report.get(pair.localCandidateId);
    const remote = report.get(pair.remoteCandidateId);
    const relayed = [local, remote].some((candidate) => candidate && candidate.candidateType === 'relay');
    stats.route = relayed ? 'Relayed' : 'Direct';
    if (typeof pair.currentRoundTripTime === 'number') stats.delayMs = pair.currentRoundTripTime * 1000;
  }
  if (stats.delayMs === undefined && remoteInbound && typeof remoteInbound.roundTripTime === 'number') {
    stats.delayMs = remoteInbound.roundTripTime * 1000;
  }
  const previous = peer.previous;
  const seconds = previous ? (now - previous.at) / 1000 : 0;
  if (inbound) {
    if (typeof inbound.jitter === 'number') stats.jitterMs = inbound.jitter * 1000;
    if (previous && previous.inbound && seconds > 0) {
      const received = inbound.packetsReceived - previous.inbound.packetsReceived;
      const lost = Math.max(0, inbound.packetsLost - previous.inbound.packetsLost);
      if (received + lost > 0) stats.lossPercent = (100 * lost) / (received + lost);
      stats.receivingKbps = ((inbound.bytesReceived - previous.inbound.bytesReceived) * 8) / 1000 / seconds;
    }
  }
  if (outbound && previous && previous.outbound && seconds > 0) {
    stats.sendingKbps = ((outbound.bytesSent - previous.outbound.bytesSent) * 8) / 1000 / seconds;
  }
  peer.previous = { at: now, inbound, outbound };
  peer.stats = stats;
}

// ---------------------------------------------------------------------------
// Downloads.

const PLATFORMS = { windows: 'Windows', linux: 'Linux', macos: 'macOS' };

function myPlatform() {
  const agent = navigator.userAgent;
  if (/Windows/.test(agent)) return 'windows';
  if (/Mac OS X|Macintosh/.test(agent) && !/Mobile/.test(agent)) return 'macos';
  if (/Linux|X11/.test(agent) && !/Android/.test(agent)) return 'linux';
  return null;
}

function megabytes(size) {
  return `${Math.round(size / 1e6)} MB`;
}

async function showDownloads() {
  const note = $('release-note');
  let body;
  try {
    const response = await fetch('/api/release');
    body = await response.json();
    if (!response.ok) throw new Error(body.error || response.statusText);
  } catch {
    note.textContent = 'The downloads could not be looked up just now. Try again in a while.';
    return;
  }
  const release = body.release;
  if (!release || release.assets.length === 0) {
    note.textContent = 'No installer has been published yet. Until then, the browser works.';
    return;
  }

  const mine = myPlatform();
  const assets = [...release.assets].sort((a, b) => (b.platform === mine) - (a.platform === mine));
  const labelOf = (asset) => {
    if (/\.pkg\.tar\.(zst|xz)$/.test(asset.name)) return 'Arch Linux';
    const kind = asset.name.match(/\.(AppImage|deb|rpm|flatpak|msi|dmg)$/i);
    return `${PLATFORMS[asset.platform] || asset.platform}${kind ? ` (.${kind[1]})` : ''}`;
  };
  const labels = assets.map(labelOf);
  // Two files that would look the same, such as one for each kind of Mac,
  // go by their names instead.
  const shown = labels.map((label, i) => (labels.indexOf(label) !== labels.lastIndexOf(label) ? assets[i].name : label));
  const primary = assets.find((asset) => asset.platform === mine) || (mine ? null : assets[0]);
  $('downloads').replaceChildren(...assets.map((asset, i) => {
    const link = document.createElement('a');
    link.className = `button${asset === primary ? ' primary' : ''}`;
    link.href = asset.download;
    link.innerHTML = icon('download');
    link.append(` ${shown[i]}`);
    link.title = `${asset.name}, ${megabytes(asset.size)}`;
    return link;
  }));

  const published = release.published ? new Date(release.published) : null;
  const when = published && !Number.isNaN(published.getTime())
    ? `, published ${published.toLocaleDateString([], { day: 'numeric', month: 'long', year: 'numeric' })}`
    : '';
  const missing = mine && !release.assets.some((asset) => asset.platform === mine)
    ? ` There is nothing for ${PLATFORMS[mine]} yet; the browser works there.`
    : '';
  const arch = release.assets.find((asset) => /\.pkg\.tar\.(zst|xz)$/.test(asset.name));
  const howTo = arch ? ` On Arch Linux, install it with sudo pacman -U ${arch.name}.` : '';
  note.textContent = `${release.name}${when}.${missing}${howTo}`;

  // In a room, a pointer to the app for what the browser cannot do.
  const ours = release.assets.find((asset) => asset.platform === mine);
  if (ours) {
    const hint = $('room-get-app');
    hint.textContent = 'Screens are shared and watched in the app. ';
    const link = document.createElement('a');
    link.href = ours.download;
    link.textContent = `Get it for ${PLATFORMS[ours.platform]}`;
    hint.append(link);
    hint.hidden = false;
  }
}

// ---------------------------------------------------------------------------
// Starting up.

$('join').addEventListener('submit', (event) => {
  event.preventDefault();
  join(true);
});
$('join-listening').addEventListener('click', () => join(false, call.wanted));
// An invite typed or pasted in shows its rooms without waiting for a join.
$('invite-token').addEventListener('change', () => useInvite(inviteIn($('invite-token').value)));
$('room').addEventListener('input', () => { roomTyped = true; });

// ?name=…&room=… fills in the form, and &autojoin joins straight away,
// which scripted tests use. The link from Copy room link carries only
// the room. ?invite=… is the token a person was sent: it is remembered, and
// taken out of the address so that it is not passed on with it.
const params = new URLSearchParams(location.search);
$('name').value = params.get('name') || settings.name;
// The room of last time is filled in for a server that lists no rooms. One
// that does has it to click, and the field is emptied unless it was typed
// in or came with the address, or the page is to join by itself.
$('room').value = params.get('room') || settings.room || 'lounge';
roomTyped = params.has('room') || params.has('autojoin');
if (params.has('invite')) {
  settings.invite = inviteIn(params.get('invite'));
  saveSettings();
  params.delete('invite');
  const rest = params.toString();
  history.replaceState(null, '', location.pathname + (rest ? `?${rest}` : ''));
}
$('invite-token').value = settings.invite;
if (!$('name').value) $('name').focus();

if (!window.RTCPeerConnection || !navigator.mediaDevices) {
  showJoinError(window.isSecureContext
    ? 'This browser cannot make calls.'
    : 'Calls need this page opened over HTTPS.');
  $('join-button').disabled = true;
}

renderMic();
listDevices();
showDownloads();
watchRooms();
askAboutInvites().then(() => {
  if (params.has('autojoin') && !$('join-button').disabled) join(true);
});
