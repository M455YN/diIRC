// A small IRC server for trying out the clients: `npm run devtools:irc [port]`.
// Listens only on this computer, without TLS, lets every account log in unless its password is `wrong`, and forgets everything when it stops.
import net from 'net';
import { pathToFileURL } from 'url';

const NAME = 'irc.localhost';
const lower = (name) => name.toLowerCase();
const isChannel = (name) => /^[#&][^\s,:\x07]{0,49}$/.test(name);

export function createIrcServer(log = () => {}) {
  const clients = new Map(); // by lowercase nick, only registered ones
  const messages = new Map(); // the newest ones by id: { author, to }, where `to` is a channel or a nick, lowercase
  let ids = 0;
  const CAPS = ['away-notify', 'message-tags', 'echo-message', 'draft/message-redaction', 'server-time', 'batch', 'draft/chathistory', 'draft/read-marker', 'sasl'];
  const kept = []; // the newest messages, for `draft/chathistory`: { time, chat, line, tags }
  const marks = new Map(); // `nick chat` -> what was read
  const channels = new Map(); // by lowercase name: { name, topic, key, flags: Set, invited: Set<client>, members: Map<client, '' | '+' | '@'> }

  const numeric = (client, code, text) => client.send(`:${NAME} ${code} ${client.nick || '*'} ${text}`);
  const joined = (client) => [...channels.values()].filter((channel) => channel.members.has(client));
  const toChannel = (channel, line, except) => {
    for (const member of channel.members.keys()) if (member !== except) member.send(line);
  };
  /** Everybody who shares a channel with the client, once each. */
  const neighbours = (client) => new Set(joined(client).flatMap((channel) => [...channel.members.keys()]));

  /** Tells those who asked for `away-notify` that somebody is away or back. */
  const awayLine = (client) => `:${client.mask()} AWAY${client.away ? ` :${client.away}` : ''}`;
  const tellAway = (client, others) => {
    for (const other of others) if (other !== client && other.awayNotify) other.send(awayLine(client));
  };

  /** How a conversation is called in the history: a channel, or two nicks. */
  const chatOf = (client, name) => (isChannel(name) ? lower(name) : [lower(client.nick), lower(name)].sort().join(' '));
  const tellWatchers = (nick, code) => {
    for (const other of clients.values()) if (other.watched.has(lower(nick))) numeric(other, code, `:${nick}`);
  };

  function leave(client, channel) {
    channel.members.delete(client);
    if (!channel.members.size) channels.delete(lower(channel.name));
  }

  function names(client, channel) {
    const sign = channel.flags.has('s') ? '@' : channel.flags.has('p') ? '*' : '=';
    let line = '';
    for (const [member, role] of channel.members) {
      if (line.length > 350) {
        numeric(client, 353, `${sign} ${channel.name} :${line.trim()}`);
        line = '';
      }
      line += `${role}${member.nick} `;
    }
    numeric(client, 353, `${sign} ${channel.name} :${line.trim()}`);
    numeric(client, 366, `${channel.name} :End of /NAMES list`);
  }

  function register(client) {
    if (client.registered || !client.nick || !client.user || client.negotiating) return;
    if (clients.has(lower(client.nick))) {
      const { nick } = client;
      client.nick = '';
      return numeric(client, 433, `${nick} :Nickname is already in use`);
    }
    client.registered = true;
    clients.set(lower(client.nick), client);
    numeric(client, '001', `:Welcome to the local IRC server, ${client.nick}`);
    numeric(client, '002', `:Your host is ${NAME}`);
    numeric(client, '004', `${NAME} luna-dev o ovimnpstk`);
    numeric(client, '005', 'CHANTYPES=#& PREFIX=(ov)@+ CHANMODES=,k,,imnpst NETWORK=Lokalny CASEMAPPING=ascii MONITOR=100 CHATHISTORY=50 :are supported by this server');
    numeric(client, 375, `:- ${NAME} -`);
    numeric(client, 372, ':- Lokalny serwer testowy. Wejdź na #test: /join #test');
    numeric(client, 376, ':End of /MOTD command.');
    tellWatchers(client.nick, 730);
    log(`+ ${client.nick}`);
  }

  function disconnect(client, reason) {
    if (client.gone) return;
    client.gone = true;
    if (client.registered) {
      const others = neighbours(client);
      others.delete(client);
      for (const other of others) other.send(`:${client.mask()} QUIT :${reason}`);
      for (const channel of joined(client)) leave(client, channel);
      clients.delete(lower(client.nick));
      tellWatchers(client.nick, 731);
      log(`- ${client.nick} (${reason})`);
    }
    client.socket.end();
  }

  /** The channel, when the client may change it; otherwise the client is told why not. */
  function operated(client, name) {
    const channel = channels.get(lower(name ?? ''));
    if (!channel) return void numeric(client, 403, `${name} :No such channel`);
    if (channel.members.get(client) !== '@') return void numeric(client, 482, `${channel.name} :You're not channel operator`);
    return channel;
  }
  const memberOf = (channel, nick) => [...channel.members.keys()].find((member) => lower(member.nick) === lower(nick ?? ''));

  const commands = {
    CAP(client, [sub, list]) {
      if (sub === 'LS') {
        client.negotiating = !client.registered;
        client.send(`:${NAME} CAP * LS :${CAPS.join(' ')}`);
      } else if (sub === 'REQ') {
        const wanted = (list ?? '').split(' ').filter(Boolean);
        const known = wanted.every((name) => CAPS.includes(name));
        client.negotiating ||= !client.registered;
        if (known) for (const name of wanted) client.caps.add(name);
        client.awayNotify = client.caps.has('away-notify');
        client.send(`:${NAME} CAP ${client.nick || '*'} ${known ? 'ACK' : 'NAK'} :${wanted.join(' ')}`);
      } else if (sub === 'END') {
        client.negotiating = false;
        register(client);
      }
    },
    PASS() {},
    AUTHENTICATE(client, [text = '']) {
      if (text === 'PLAIN') return client.send('AUTHENTICATE +');
      const [, account, password] = Buffer.from(text, 'base64').toString().split('\0');
      if (!account || !password || password === 'wrong') return numeric(client, 904, ':SASL authentication failed');
      numeric(client, 900, `${client.nick}!*@localhost ${account} :You are now logged in as ${account}`);
      numeric(client, 903, ':SASL authentication successful');
    },
    MONITOR(client, [action, list = '']) {
      const nicks = list.split(',').filter(Boolean);
      for (const nick of nicks) client.watched[action === '-' ? 'delete' : 'add'](lower(nick));
      if (action !== '+') return;
      for (const nick of nicks) numeric(client, clients.has(lower(nick)) ? 730 : 731, `:${nick}`);
    },
    MARKREAD(client, [name = '', mark]) {
      const key = `${lower(client.nick)} ${lower(name)}`;
      if (mark && mark > (marks.get(key) ?? '')) marks.set(key, mark);
      client.send(`:${NAME} MARKREAD ${name} ${marks.get(key) ?? '*'}`);
    },
    // Only what Luna uses: TARGETS, BETWEEN and BEFORE, with timestamps.
    CHATHISTORY(client, [sub, ...args]) {
      const time = (text = '') => text.replace('timestamp=', '');
      const limit = Math.min(Number(args.at(-1)) || 50, 50);
      if (sub === 'TARGETS') {
        const [from, to] = args.map(time);
        const found = new Map();
        for (const { chat, time: at } of kept) {
          const nicks = chat.split(' ');
          if (at > from && at < to && nicks.length === 2 && nicks.includes(lower(client.nick))) found.set(nicks.find((nick) => nick !== lower(client.nick)) ?? nicks[0], at);
        }
        for (const [nick, at] of [...found].slice(0, limit)) client.send(`:${NAME} CHATHISTORY TARGETS ${nick} ${at}`);
        return;
      }
      const [name, from, to] = args;
      if (isChannel(name ?? '') && !channels.get(lower(name))?.members.has(client)) {
        return client.send(`:${NAME} FAIL CHATHISTORY INVALID_TARGET ${sub} ${name} :You are not there`);
      }
      const all = kept.filter((message) => message.chat === chatOf(client, name ?? ''));
      const found = sub === 'BETWEEN' ? all.filter((message) => message.time > time(from) && message.time < time(to)).slice(0, limit) : all.filter((message) => message.time < time(from)).slice(-limit);
      const batch = `h${(ids += 1)}`;
      client.send(`:${NAME} BATCH +${batch} chathistory ${name}`);
      for (const { time: at, tags, line } of found) client.send(`@${[`batch=${batch}`, `time=${at}`, ...tags].join(';')} ${line}`);
      client.send(`:${NAME} BATCH -${batch}`);
    },
    NICK(client, [nick]) {
      if (!nick || !/^[^\s#&:@+!,*?0-9-][^\s:@!,*?]{0,29}$/.test(nick)) return numeric(client, 432, `${nick ?? '*'} :Erroneous nickname`);
      const owner = clients.get(lower(nick));
      if (owner && owner !== client) return numeric(client, 433, `${nick} :Nickname is already in use`);
      if (client.registered) {
        const line = `:${client.mask()} NICK :${nick}`;
        for (const other of neighbours(client).add(client)) other.send(line);
        clients.delete(lower(client.nick));
        clients.set(lower(nick), client);
      }
      client.nick = nick;
      register(client);
    },
    USER(client, [user, , , real]) {
      client.user ||= (user || 'user').replace(/[^\w.-]/g, '').slice(0, 10) || 'user';
      client.real = real || client.user;
      register(client);
    },
    PING: (client, [token]) => client.send(`:${NAME} PONG ${NAME} :${token ?? ''}`),
    PONG() {},
    QUIT: (client, [reason]) => disconnect(client, `Quit: ${reason ?? ''}`),
    JOIN(client, [list = '', keys = '']) {
      for (const [index, name] of list.split(',').entries()) {
        if (!isChannel(name)) {
          numeric(client, 403, `${name} :No such channel`);
          continue;
        }
        const channel = channels.get(lower(name)) ?? { name, topic: '', key: '', flags: new Set(), invited: new Set(), members: new Map() };
        if (channel.members.has(client)) continue;
        if (channel.flags.has('i') && !channel.invited.has(client)) {
          numeric(client, 473, `${channel.name} :Cannot join channel (+i)`);
          continue;
        }
        if (channel.key && keys.split(',')[index] !== channel.key) {
          numeric(client, 475, `${channel.name} :Cannot join channel (+k)`);
          continue;
        }
        channel.invited.delete(client);
        channels.set(lower(name), channel);
        channel.members.set(client, channel.members.size ? '' : '@');
        toChannel(channel, `:${client.mask()} JOIN ${channel.name}`);
        if (client.caps.has('draft/read-marker')) commands.MARKREAD(client, [channel.name]);
        if (client.away) tellAway(client, channel.members.keys());
        if (channel.topic) numeric(client, 332, `${channel.name} :${channel.topic}`);
        names(client, channel);
      }
    },
    PART(client, [list = '', reason = '']) {
      for (const name of list.split(',')) {
        const channel = channels.get(lower(name));
        if (!channel?.members.has(client)) {
          numeric(client, 442, `${name} :You're not on that channel`);
          continue;
        }
        toChannel(channel, `:${client.mask()} PART ${channel.name} :${reason}`);
        leave(client, channel);
      }
    },
    TOPIC(client, [name, topic]) {
      const channel = channels.get(lower(name ?? ''));
      if (!channel?.members.has(client)) return numeric(client, 442, `${name} :You're not on that channel`);
      if (topic === undefined) return numeric(client, channel.topic ? 332 : 331, `${channel.name} :${channel.topic || 'No topic is set'}`);
      if (channel.flags.has('t') && !operated(client, name)) return;
      channel.topic = topic;
      toChannel(channel, `:${client.mask()} TOPIC ${channel.name} :${topic}`);
    },
    NAMES(client, [name]) {
      const channel = channels.get(lower(name ?? ''));
      if (channel) names(client, channel);
      else numeric(client, 366, `${name ?? '*'} :End of /NAMES list`);
    },
    LIST(client) {
      for (const { name, topic, members, flags } of channels.values()) if (!(flags.has('s') || flags.has('p')) || members.has(client)) numeric(client, 322, `${name} ${members.size} :${topic}`);
      numeric(client, 323, ':End of /LIST');
    },
    KICK(client, [name, nick, reason = '']) {
      const channel = operated(client, name);
      if (!channel) return;
      const member = memberOf(channel, nick);
      if (!member) return numeric(client, 441, `${nick} ${channel.name} :They aren't on that channel`);
      toChannel(channel, `:${client.mask()} KICK ${channel.name} ${member.nick} :${reason}`);
      leave(member, channel);
    },
    INVITE(client, [nick, name]) {
      const channel = operated(client, name);
      if (!channel) return;
      const person = clients.get(lower(nick ?? ''));
      if (!person) return numeric(client, 401, `${nick} :No such nick`);
      if (channel.members.has(person)) return numeric(client, 443, `${person.nick} ${channel.name} :is already on channel`);
      channel.invited.add(person);
      numeric(client, 341, `${person.nick} ${channel.name}`);
      person.send(`:${client.mask()} INVITE ${person.nick} :${channel.name}`);
    },
    // Only o, v, k and the flags i, m, n, p, s and t, one at a time.
    MODE(client, [name, mode, nick]) {
      if (!isChannel(name ?? '')) return;
      if (!mode) {
        const known = channels.get(lower(name));
        return numeric(client, 324, `${name} +${[...(known?.flags ?? [])].join('')}${known?.key ? 'k *' : ''}`);
      }
      const [, sign, letter] = mode.match(/^([+-])([ovkimnpst])$/) ?? [];
      if (!sign) return numeric(client, 472, `${mode.replace(/^[+-]/, '')} :is unknown mode char to me`);
      const channel = operated(client, name);
      if (!channel) return;
      if (letter === 'k') {
        if (sign === '+' && !nick) return numeric(client, 461, 'MODE :Not enough parameters');
        channel.key = sign === '+' ? nick : '';
        return toChannel(channel, `:${client.mask()} MODE ${channel.name} ${mode} ${nick || '*'}`);
      }
      if (!'ov'.includes(letter)) {
        if (sign === '+') channel.flags.add(letter);
        else channel.flags.delete(letter);
        return toChannel(channel, `:${client.mask()} MODE ${channel.name} ${mode}`);
      }
      const member = memberOf(channel, nick);
      if (!member) return numeric(client, 441, `${nick} ${channel.name} :They aren't on that channel`);
      channel.members.set(member, sign === '-' ? '' : letter === 'o' ? '@' : '+');
      toChannel(channel, `:${client.mask()} MODE ${channel.name} ${mode} ${member.nick}`);
    },
    WHO(client, [name]) {
      const person = clients.get(lower(name ?? ''));
      const found = person ? [[person, '']] : (channels.get(lower(name ?? ''))?.members ?? []);
      for (const [member, role] of found) {
        numeric(client, 352, `${person ? '*' : name} ${member.user} localhost ${NAME} ${member.nick} ${member.away ? 'G' : 'H'}${role} :0 ${member.real}`);
      }
      numeric(client, 315, `${name ?? '*'} :End of /WHO list`);
    },
    AWAY(client, [reason]) {
      client.away = reason || '';
      numeric(client, client.away ? 306 : 305, client.away ? ':You have been marked as being away' : ':You are no longer marked as being away');
      tellAway(client, neighbours(client));
    },
    WHOIS(client, params) {
      const nick = params.at(-1) ?? '';
      const found = clients.get(lower(nick));
      if (found) {
        numeric(client, 311, `${found.nick} ${found.user} localhost * :${found.real}`);
        if (found.away) numeric(client, 301, `${found.nick} :${found.away}`);
        const list = joined(found).map((channel) => channel.members.get(found) + channel.name);
        if (list.length) numeric(client, 319, `${found.nick} :${list.join(' ')}`);
      } else {
        numeric(client, 401, `${nick} :No such nick`);
      }
      numeric(client, 318, `${nick} :End of /WHOIS list`);
    },
  };

  const speak = (command) => (client, [targets = '', text], tags) => {
    if (!text && command !== 'TAGMSG') return;
    for (const target of targets.split(',')) {
      const id = `m${Date.now().toString(36)}-${(ids += 1)}`;
      // Says it to somebody as far as they understand it.
      const say = (other, name) => {
        const tagged = other.caps.has('message-tags');
        if (!tagged && command === 'TAGMSG') return;
        other.send(`${tagged ? `@${[`msgid=${id}`, ...tags].join(';')} ` : ''}:${client.mask()} ${command} ${name}${text ? ` :${text}` : ''}`);
      };
      const sent = (name) => {
        messages.set(id, { author: client, to: lower(name) });
        if (messages.size > 1000) messages.delete(messages.keys().next().value);
        if (command !== 'TAGMSG') kept.push({ time: new Date().toISOString(), chat: chatOf(client, name), id, tags: [`msgid=${id}`, ...tags], line: `:${client.mask()} ${command} ${name} :${text}` });
        if (kept.length > 5000) kept.shift();
        if (client.caps.has('echo-message')) say(client, name);
      };
      const channel = channels.get(lower(target));
      const person = clients.get(lower(target));
      if (channel?.members.has(client) && (channel.members.get(client) || !channel.flags.has('m'))) {
        for (const member of channel.members.keys()) if (member !== client) say(member, channel.name);
        sent(channel.name);
      } else if (person) {
        say(person, person.nick);
        sent(person.nick);
        if (person.away && command === 'PRIVMSG') numeric(client, 301, `${person.nick} :${person.away}`);
      }
      else if (command === 'PRIVMSG') numeric(client, isChannel(target) ? 404 : 401, `${target} :Cannot send there`);
    }
  };
  commands.PRIVMSG = speak('PRIVMSG');
  commands.NOTICE = speak('NOTICE');
  commands.TAGMSG = speak('TAGMSG');
  commands.REDACT = (client, [target = '', id = '', reason]) => {
    const fail = (code, why) => client.send(`:${NAME} FAIL REDACT ${code} ${target || '*'} ${id || '*'} :${why}`);
    const message = messages.get(id);
    if (!message || message.to !== lower(target)) return fail('UNKNOWN_MSGID', 'This message does not exist or is too old');
    const channel = channels.get(lower(target));
    if (message.author !== client && channel?.members.get(client) !== '@') return fail('REDACT_FORBIDDEN', 'You can delete only your own messages');
    messages.delete(id);
    const index = kept.findIndex((one) => one.id === id);
    if (index >= 0) kept.splice(index, 1);
    for (const other of channel ? channel.members.keys() : [clients.get(lower(target)), client]) {
      if (other?.caps.has('draft/message-redaction')) other.send(`:${client.mask()} REDACT ${target} ${id}${reason ? ` :${reason}` : ''}`);
    }
  };

  const BEFORE_REGISTRATION = ['CAP', 'PASS', 'AUTHENTICATE', 'NICK', 'USER', 'PING', 'PONG', 'QUIT'];

  function receive(client, line) {
    const tags = (/^@(\S+)/.exec(line)?.[1] ?? '').split(';').filter((tag) => tag.startsWith('+'));
    const [head, ...rest] = line.replace(/^@\S+ +/, '').replace(/^:\S+ +/, '').split(/ :(.*)/s);
    const [command, ...params] = head.split(/ +/).filter(Boolean);
    if (!command) return;
    if (rest.length) params.push(rest[0]);
    const name = command.toUpperCase();
    if (!Object.hasOwn(commands, name)) return numeric(client, 421, `${command} :Unknown command`);
    if (!client.registered && !BEFORE_REGISTRATION.includes(name)) return numeric(client, 451, ':You have not registered');
    commands[name](client, params, tags);
  }

  return net.createServer((socket) => {
    const client = {
      socket,
      nick: '',
      user: '',
      registered: false,
      caps: new Set(),
      watched: new Set(),
      send(line) {
        if (!socket.writable) return;
        // With the time in front, unless it is an older message that has its own.
        const timed = client.caps.has('server-time') && line.startsWith(':') ? `@time=${new Date().toISOString()} ${line}` : client.caps.has('server-time') && line.startsWith('@msgid=') ? `@time=${new Date().toISOString()};${line.slice(1)}` : line;
        socket.write(`${timed}\r\n`);
      },
      mask: () => `${client.nick}!${client.user}@localhost`,
    };
    let buffer = '';
    socket.setEncoding('utf8');
    socket.on('data', (data) => {
      const lines = (buffer + data).split(/\r?\n/);
      buffer = lines.pop();
      if (buffer.length > 8192) return disconnect(client, 'Line too long');
      for (const line of lines) if (!client.gone) receive(client, line);
    });
    // Finds clients that vanished without saying so.
    let silent = false;
    socket.on('data', () => (silent = false));
    const ping = setInterval(() => {
      if (silent) return disconnect(client, 'Ping timeout');
      silent = true;
      client.send(`PING :${NAME}`);
    }, 60_000);
    socket.on('error', () => disconnect(client, 'Connection reset'));
    socket.on('close', () => {
      clearInterval(ping);
      disconnect(client, 'Connection closed');
    });
  });
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const port = Number(process.argv[2] ?? 6667);
  const server = createIrcServer((line) => console.log(line));
  server.on('error', (error) => {
    console.error(error.code === 'EADDRINUSE' ? `Port ${port} is taken. Another one: npm run devtools:irc 6668` : error.message);
    process.exit(1);
  });
  server.listen(port, '127.0.0.1', () => console.log(`IRC server: 127.0.0.1, port ${port}, TLS off. Ctrl+C stops it.`));
}
