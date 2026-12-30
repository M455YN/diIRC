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

test('others see who is away', async () => {
  const ewa = connect('ewa');
  await ewa.expect(/ CAP \* LS :away-notify /);
  ewa.send('CAP REQ :away-notify\r\nCAP REQ :unknown\r\nJOIN #away');
  await ewa.expect(/ ACK :away-notify$/);
  await ewa.expect(/ NAK :unknown$/);
  const iza = connect('iza');
  await iza.expect(/ 376 /);
  iza.send('AWAY :obiad\r\nJOIN #away');
  await iza.expect(/ 306 iza /);
  await ewa.expect(/^:iza!\S+ AWAY :obiad$/);
  ewa.send('WHO iza\r\nPRIVMSG iza :hej');
  await ewa.expect(/ 352 ewa \* iza localhost \S+ iza G :0 iza$/);
  await ewa.expect(/ 301 ewa iza :obiad$/);
  iza.send('AWAY');
  await iza.expect(/ 305 iza /);
  await ewa.expect(/^:iza!\S+ AWAY$/);
  ewa.socket.destroy();
  iza.socket.destroy();
});

test('a channel has a password, flags and invitations', async () => {
  const op = connect('op');
  await op.expect(/ 376 /);
  op.send('JOIN #k\r\nMODE #k +k tajne\r\nMODE #k +t\r\nMODE #k +x\r\nMODE #k');
  await op.expect(/^:op!\S+ MODE #k \+k tajne$/);
  await op.expect(/ 472 op x /);
  await op.expect(/ 324 op #k \+tk \*$/);
  const gość = connect('gosc');
  await gość.expect(/ 376 /);
  gość.send('JOIN #k zle');
  await gość.expect(/ 475 gosc #k /);
  gość.send('JOIN #k tajne\r\nTOPIC #k :x\r\nMODE #k +i');
  await gość.expect(/ JOIN #k$/);
  await gość.expect(/ 482 gosc #k /);
  gość.send('PART #k');
  op.send('MODE #k -k *\r\nMODE #k +i\r\nMODE #k +s');
  await op.expect(/ MODE #k \+s$/);
  gość.send('LIST\r\nJOIN #k');
  await gość.expect(/ 473 gosc #k /);
  assert.doesNotMatch(gość.text(), / 322 gosc #k /);
  op.send('LIST\r\nNAMES #k\r\nINVITE gosc #k');
  await op.expect(/ 322 op #k /);
  await op.expect(/ 341 op gosc #k$/);
  await gość.expect(/ INVITE gosc :#k$/);
  gość.send('JOIN #k');
  await op.expect(/^:gosc!\S+ JOIN #k$/);
  op.socket.destroy();
  gość.socket.destroy();
});

test('messages have ids and can be deleted', async () => {
  const [ola, jan, old] = ['ola2', 'jan2', 'old2'].map(connect);
  for (const one of [ola, jan]) one.send('CAP REQ :message-tags\r\nCAP REQ :echo-message\r\nCAP REQ :draft/message-redaction');
  for (const one of [ola, jan, old]) {
    await one.expect(/ 376 /);
    one.send('JOIN #r');
    await one.expect(/ 366 \S+ #r /);
  }
  ola.send('@+draft/reply=x;evil=1 PRIVMSG #r :sekret');
  const id = /msgid=([^;]+);\+draft\/reply=x :ola2!/.exec(await jan.expect(/ PRIVMSG #r :sekret$/))[1];
  await ola.expect(/^@msgid=.* PRIVMSG #r :sekret$/);
  await old.expect(/^:ola2!\S+ PRIVMSG #r :sekret$/);
  jan.send(`REDACT #r ${id}`);
  await jan.expect(/ FAIL REDACT REDACT_FORBIDDEN #r /);
  ola.send(`REDACT #r ${id} :literówka`);
  await jan.expect(/^:ola2!\S+ REDACT #r \S+ :literówka$/);
  await ola.expect(/^:ola2!\S+ REDACT #r /);
  ola.send(`REDACT #r ${id}`);
  await ola.expect(/ FAIL REDACT UNKNOWN_MSGID #r /);
  assert.doesNotMatch(old.text(), /REDACT/);
  for (const one of [ola, jan, old]) one.socket.destroy();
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

test('keeps the history, what was read and who is there, and lets accounts log in', async () => {
  const ala = connect('Iga');
  await ala.expect(/ 376 /);
  ala.send('CAP REQ :server-time batch draft/chathistory message-tags\r\nJOIN #kept\r\nMONITOR + Jan');
  await ala.expect(/ 731 Iga :Jan$/);
  ala.send('PRIVMSG #kept :one\r\nPRIVMSG #kept :two\r\nCHATHISTORY BETWEEN #kept timestamp=2020-01-01T00:00:00.000Z timestamp=2999-01-01T00:00:00.000Z 1');
  await ala.expect(/^@batch=h\d+;time=\S+;msgid=\S+ :Iga!\S+ PRIVMSG #kept :one$/);
  await ala.expect(/ BATCH -h\d+$/);
  assert.ok(!ala.text().includes(':two'), 'one is the limit');
  ala.send('MARKREAD #kept timestamp=2026-01-01T00:00:00.000Z\r\nMARKREAD #kept');
  await ala.expect(/ MARKREAD #kept timestamp=2026-01-01T00:00:00.000Z$/);
  const jan = connect('Jan');
  await ala.expect(/ 730 Iga :Jan$/);
  const login = (password) => Buffer.from(`jan\0jan\0${password}`).toString('base64');
  jan.send(`AUTHENTICATE PLAIN\r\nAUTHENTICATE ${login('wrong')}`);
  await jan.expect(/ 904 /);
  jan.send(`AUTHENTICATE ${login('good')}`);
  await jan.expect(/ 903 /);
  ala.socket.destroy();
  jan.socket.destroy();
});
