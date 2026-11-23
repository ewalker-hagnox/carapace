import { TestBed } from '@angular/core/testing';
import { provideTaiga } from '@taiga-ui/core';
import { POLYMORPHEUS_CONTEXT } from '@taiga-ui/polymorpheus';
import { MissingVariables } from './missing-variables';

describe('MissingVariables', () => {
  it('names the variables and opens the layer to fix them, closing the toast', async () => {
    const open = vi.fn();
    const complete = vi.fn();
    await TestBed.configureTestingModule({
      imports: [MissingVariables],
      providers: [
        provideTaiga(),
        {
          provide: POLYMORPHEUS_CONTEXT,
          useValue: {
            data: { text: 'db_host is not defined in Prod.', link: 'Open Prod variables', open },
            $implicit: { complete },
          },
        },
      ],
    }).compileComponents();
    const fixture = TestBed.createComponent(MissingVariables);
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    expect(el.textContent).toContain('db_host is not defined in Prod.');
    const link = el.querySelector<HTMLButtonElement>('[data-testid="missing-variables-open"]')!;
    expect(link.textContent?.trim()).toBe('Open Prod variables');
    link.click();
    expect(open).toHaveBeenCalledOnce();
    expect(complete).toHaveBeenCalledOnce();
  });
});
