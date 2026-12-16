import type { RequestRow } from '../../core/ipc/config.models';
import { joinUrl, mergeQuery, splitUrl } from './url-params';

const on = (name: string, value = ''): RequestRow => ({ name, value, enabled: true });
const off = (name: string, value = ''): RequestRow => ({ name, value, enabled: false });

describe('url-params', () => {
  it('splits the base from the query rows, templates kept as typed', () => {
    expect(splitUrl('https://${a}/users?x=${b}&y')).toEqual({
      base: 'https://${a}/users',
      rows: [on('x', '${b}'), on('y')],
    });
  });

  it('keeps a URL without query whole', () => {
    expect(splitUrl('https://${host}/a')).toEqual({ base: 'https://${host}/a', rows: [] });
  });

  it('does not split on a ? that is not outside a reference, and keeps $$ literal', () => {
    expect(splitUrl('https://a/$$?q=1')).toEqual({ base: 'https://a/$$', rows: [on('q', '1')] });
    expect(splitUrl('https://a/${b}')).toEqual({ base: 'https://a/${b}', rows: [] });
  });

  it('keeps the fragment in the base and only the first = splits a piece', () => {
    expect(splitUrl('https://a/?x=1=2&&y=#top')).toEqual({
      base: 'https://a/#top',
      rows: [on('x', '1=2'), on('y')],
    });
  });

  it('keeps duplicate keys as separate rows', () => {
    expect(splitUrl('https://a?id=1&id=2').rows).toEqual([on('id', '1'), on('id', '2')]);
  });

  it('joins the enabled rows only, before the fragment', () => {
    expect(joinUrl('https://a/#top', [on('x', '1'), off('y', '2'), on('z')])).toBe(
      'https://a/?x=1&z#top',
    );
    expect(joinUrl('https://a', [off('y', '2')])).toBe('https://a');
  });

  it('round-trips what the user typed when the pieces are complete', () => {
    const typed = 'https://${a}?x=${b}&y&id=1&id=2';
    const { base, rows } = splitUrl(typed);
    expect(joinUrl(base, rows)).toBe(typed);
  });

  it('merges parsed rows into the enabled slots and keeps disabled rows in place', () => {
    const current = [on('a', '1'), off('b', '2'), on('c', '3')];
    expect(mergeQuery(current, [on('a', '9')])).toEqual([on('a', '9'), off('b', '2')]);
    expect(mergeQuery(current, [on('a', '1'), on('c', '3'), on('d')])).toEqual([
      on('a', '1'),
      off('b', '2'),
      on('c', '3'),
      on('d'),
    ]);
    expect(mergeQuery([off('b')], [])).toEqual([off('b')]);
  });
});
