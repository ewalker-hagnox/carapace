import { TestBed } from '@angular/core/testing';
import { EnvMarker } from './env-marker';

describe('EnvMarker', () => {
  function render(kind: 'production' | 'staging' | 'development' | 'other', name = 'Prod') {
    const fixture = TestBed.createComponent(EnvMarker);
    fixture.componentRef.setInput('environment', { name, kind });
    fixture.detectChanges();
    return fixture.nativeElement.querySelector('[data-testid="env-marker"]') as HTMLElement;
  }

  it('shows the name with the kind in data-kind and the accessible name', () => {
    const badge = render('production');
    expect(badge.textContent?.trim()).toBe('Prod');
    expect(badge.dataset['kind']).toBe('production');
    expect(badge.getAttribute('aria-label')).toBe('Prod, production environment');
  });

  it('marks production with a solid destructive badge and a shield', () => {
    const badge = render('production');
    expect(badge.getAttribute('data-appearance')).toBe('primary-destructive');
    expect(badge.hasAttribute('data-icon-start')).toBe(true);
  });

  it.each([
    ['staging', 'warning'],
    ['development', 'positive'],
    ['other', 'neutral'],
  ] as const)('colours %s as %s without an icon', (kind, appearance) => {
    const badge = render(kind, 'Env');
    expect(badge.getAttribute('data-appearance')).toBe(appearance);
    expect(badge.hasAttribute('data-icon-start')).toBe(false);
  });

  it('shows a deleted environment as a neutral marker without the shield, named as deleted', () => {
    const fixture = TestBed.createComponent(EnvMarker);
    fixture.componentRef.setInput('environment', { name: 'Prod', kind: 'production' });
    fixture.componentRef.setInput('deleted', true);
    fixture.detectChanges();
    const badge = fixture.nativeElement.querySelector('[data-testid="env-marker"]') as HTMLElement;
    expect(badge.textContent?.trim()).toBe('Prod');
    expect(badge.getAttribute('data-appearance')).toBe('neutral');
    expect(badge.hasAttribute('data-icon-start')).toBe(false);
    expect(badge.dataset['deleted']).toBe('true');
    expect(badge.getAttribute('aria-label')).toBe('Prod, deleted environment');
  });

  it('is small unless a size is given', () => {
    expect(render('other').getAttribute('data-size')).toBe('s');
    const fixture = TestBed.createComponent(EnvMarker);
    fixture.componentRef.setInput('environment', { name: 'Dev', kind: 'development' });
    fixture.componentRef.setInput('size', 'l');
    fixture.detectChanges();
    const badge = fixture.nativeElement.querySelector('[data-testid="env-marker"]') as HTMLElement;
    expect(badge.getAttribute('data-size')).toBe('l');
  });
});
