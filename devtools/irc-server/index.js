// A small IRC server for trying out the clients: `npm run devtools:irc [port]`.
// Listens only on this computer, without TLS or accounts, and forgets everything when it stops.
import net from 'net';
import { pathToFileURL } from 'url';

const NAME = 'irc.localhost';
const lower = (name) => name.toLowerCase();
const isChannel = (name) => /^[#&][^\s,:\x07]{0,49}$/.test(name);

export function createIrcServer(log = () => {}) {
  const clients = new Map(); // by lowercase nick, only registered ones
  const channels = new Map(); // by lowercase name: { name, topic, members: Map<client, '' | '+' | '@'> }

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

  function leave(client, channel) {
    channel.members.delete(client);
    if (!channel.members.size) channels.delete(lower(channel.name));
  }

  function names(client, channel) {
    let line = '';
    for (const [member, role] of channel.members) {
      if (line.length > 350) {
        numeric(client, 353, `= ${channel.name} :${line.trim()}`);
        line = '';
      }
      line += `${role}${member.nick} `;
    }
    numeric(client, 353, `= ${channel.name} :${line.trim()}`);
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
    numeric(client, '004', `${NAME} luna-dev o ov`);
    numeric(client, '005', 'CHANTYPES=#& PREFIX=(ov)@+ NETWORK=Lokalny CASEMAPPING=ascii :are supported by this server');
    numeric(client, 375, `:- ${NAME} -`);
    numeric(client, 372, ':- Lokalny serwer testowy. Wejdź na #test: /join #test');
    numeric(client, 376, ':End of /MOTD command.');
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
        client.send(`:${NAME} CAP * LS :away-notify`);
      } else if (sub === 'REQ') {
        const wanted = (list ?? '').trim();
        const known = wanted === 'away-notify';
        client.awayNotify ||= known;
        client.send(`:${NAME} CAP ${client.nick || '*'} ${known ? 'ACK' : 'NAK'} :${wanted}`);
      } else if (sub === 'END') {
        client.negotiating = false;
        register(client);
      }
    },
    PASS() {},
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
    JOIN(client, [list = '']) {
      for (const name of list.split(',')) {
        if (!isChannel(name)) {
          numeric(client, 403, `${name} :No such channel`);
          continue;
        }
        const channel = channels.get(lower(name)) ?? { name, topic: '', members: new Map() };
        if (channel.members.has(client)) continue;
        channels.set(lower(name), channel);
        channel.members.set(client, channel.members.size ? '' : '@');
        toChannel(channel, `:${client.mask()} JOIN ${channel.name}`);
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
      channel.topic = topic;
      toChannel(channel, `:${client.mask()} TOPIC ${channel.name} :${topic}`);
    },
    NAMES(client, [name]) {
      const channel = channels.get(lower(name ?? ''));
      if (channel) names(client, channel);
      else numeric(client, 366, `${name ?? '*'} :End of /NAMES list`);
    },
    LIST(client) {
      for (const { name, topic, members } of channels.values()) numeric(client, 322, `${name} ${members.size} :${topic}`);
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
    // Only +o, -o, +v and -v, one at a time.
    MODE(client, [name, mode, nick]) {
      if (!isChannel(name ?? '')) return;
      if (!mode) return numeric(client, 324, `${name} +`);
      const [, sign, letter] = mode.match(/^([+-])([ov])$/) ?? [];
      if (!sign) return numeric(client, 472, `${mode} :is unknown mode char to me`);
      const channel = operated(client, name);
      if (!channel) return;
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

  const speak = (command) => (client, [targets = '', text]) => {
    if (!text) return;
    for (const target of targets.split(',')) {
      const line = (name) => `:${client.mask()} ${command} ${name} :${text}`;
      const channel = channels.get(lower(target));
      const person = clients.get(lower(target));
      if (channel?.members.has(client)) toChannel(channel, line(channel.name), client);
      else if (person) {
        person.send(line(person.nick));
        if (person.away && command === 'PRIVMSG') numeric(client, 301, `${person.nick} :${person.away}`);
      }
      else if (command === 'PRIVMSG') numeric(client, isChannel(target) ? 404 : 401, `${target} :Cannot send there`);
    }
  };
  commands.PRIVMSG = speak('PRIVMSG');
  commands.NOTICE = speak('NOTICE');

  const BEFORE_REGISTRATION = ['CAP', 'PASS', 'NICK', 'USER', 'PING', 'PONG', 'QUIT'];

  function receive(client, line) {
    const [head, ...rest] = line.replace(/^@\S+ +/, '').replace(/^:\S+ +/, '').split(/ :(.*)/s);
    const [command, ...params] = head.split(/ +/).filter(Boolean);
    if (!command) return;
    if (rest.length) params.push(rest[0]);
    const name = command.toUpperCase();
    if (!Object.hasOwn(commands, name)) return numeric(client, 421, `${command} :Unknown command`);
    if (!client.registered && !BEFORE_REGISTRATION.includes(name)) return numeric(client, 451, ':You have not registered');
    commands[name](client, params);
  }

  return net.createServer((socket) => {
    const client = {
      socket,
      nick: '',
      user: '',
      registered: false,
      send: (line) => socket.writable && socket.write(`${line}\r\n`),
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
