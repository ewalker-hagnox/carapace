import { TestBed } from '@angular/core/testing';
import { MethodBadge } from './method-badge';

describe('MethodBadge', () => {
  function render(method: string, full = false): HTMLElement {
    const fixture = TestBed.createComponent(MethodBadge);
    fixture.componentRef.setInput('method', method);
    fixture.componentRef.setInput('full', full);
    fixture.detectChanges();
    return fixture.nativeElement.querySelector('[data-testid="method-badge"]');
  }

  it('shows the short label with the full method as its name', () => {
    const badge = render('DELETE');
    expect(badge.textContent?.trim()).toBe('DEL');
    expect(badge.getAttribute('aria-label')).toBe('DELETE');
    expect(badge.getAttribute('data-method')).toBe('DELETE');
    expect(badge.getAttribute('data-appearance')).toBe('negative');
  });

  it('shows the full word on request and keeps a pale look for every method', () => {
    expect(render('OPTIONS', true).textContent?.trim()).toBe('OPTIONS');
    expect(render('GET').getAttribute('data-appearance')).toBe('positive');
    expect(render('PATCH').getAttribute('data-appearance')).toBe('accent');
    expect(render('HEAD').getAttribute('data-appearance')).toBe('neutral');
  });
});
