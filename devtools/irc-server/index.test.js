// node --test devtools/irc-server
import assert from 'node:assert/strict';
import net from 'node:net';
import { after, before, test } from 'node:test';
import { createIrcServer } from './index.js';

const server = createIrcServer();
before(() => new Promise((done) => server.listen(0, '127.0.0.1', done)));
after(() => server.close());

/** Connects; `expect` waits for a line that matches and returns it. */
function connect(nick) {
  const socket = net.connect(server.address().port, '127.0.0.1');
  let text = '';
  socket.on('data', (data) => (text += data));
  const send = (line) => socket.write(`${line}\r\n`);
  send(`CAP LS 302\r\nNICK ${nick}\r\nUSER ${nick} 0 * :${nick}\r\nCAP END`);
  const expect = async (pattern) => {
    for (let i = 0; i < 100; i++) {
      const found = text.split('\r\n').find((line) => pattern.test(line));
      if (found) return found;
      await new Promise((done) => setTimeout(done, 10));
    }
    assert.fail(`${nick}: no ${pattern} in\n${text}`);
  };
  return { send, expect, socket, text: () => text };
}

test('two people talk, get kicked and leave', async () => {
  const ala = connect('Ala');
  await ala.expect(/ 001 Ala /);
  ala.send('JOIN #test');
  await ala.expect(/ 353 Ala = #test :@Ala$/);

  const ola = connect('ola');
  await ola.expect(/ 376 /);
  ola.send('JOIN #TEST');
  await ola.expect(/ 353 ola = #test :@Ala ola$/);
  await ala.expect(/^:ola!ola@localhost JOIN #test$/);

  ola.send('PRIVMSG #test :zażółć : gęślą');
  await ala.expect(/^:ola!\S+ PRIVMSG #test :zażółć : gęślą$/);
  ala.send('PRIVMSG OLA :hej');
  await ola.expect(/^:Ala!\S+ PRIVMSG ola :hej$/);
  assert.ok(!ola.text().includes('zażółć'), 'nobody gets their own message');

  ola.send('KICK #test ala');
  await ola.expect(/ 482 /);
  ala.send('MODE #test +o ola');
  await ola.expect(/ MODE #test \+o ola$/);
  ola.send('KICK #test ala :pa');
  await ala.expect(/ KICK #test Ala :pa$/);

  ala.send('JOIN #test\r\nNICK ela');
  await ola.expect(/^:Ala!\S+ NICK :ela$/);
  ala.socket.destroy();
  await ola.expect(/^:ela!\S+ QUIT :/);
  ola.socket.destroy();
});

test('a taken nick is refused and another one accepted', async () => {
  const first = connect('jan');
  await first.expect(/ 001 /);
  const second = connect('JAN');
  await second.expect(/ 433 /);
  second.send('NICK jan_');
  await second.expect(/ 001 jan_ /);
  second.send('constructor x\r\nJOIN bez-krzyzyka');
  await second.expect(/ 421 /);
  await second.expect(/ 403 /);
  first.socket.destroy();
  second.socket.destroy();
});
