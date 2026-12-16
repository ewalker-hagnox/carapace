import {
  afterNextRender,
  Component,
  computed,
  inject,
  Injector,
  input,
  output,
  viewChildren,
} from '@angular/core';
import { TuiHint, TuiIcon, TuiTitle } from '@taiga-ui/core';
import { TuiHeader } from '@taiga-ui/layout';
import type { RequestNode } from '../../../core/ipc/config.models';
import type { RequestGroup } from '../board';
import { RequestCard } from '../request-card/request-card';

let boards = 0;

/** Request cards in one section per collection path, like the host groups. */
@Component({
  imports: [RequestCard, TuiHeader, TuiHint, TuiIcon, TuiTitle],
  selector: 'app-request-groups',
  styleUrl: './request-groups.scss',
  templateUrl: './request-groups.html',
})
export class RequestGroups {
  private readonly injector = inject(Injector);

  readonly groups = input.required<readonly RequestGroup[]>();
  /** Under a page section heading (Home): group headings go one level down. */
  readonly nested = input(false);
  /** The last visible card was deleted: focus belongs elsewhere (the search). */
  readonly lastRemoved = output();

  private readonly cards = viewChildren(RequestCard);
  protected readonly uid = ++boards;
  private readonly order = computed(() =>
    this.groups().flatMap((g) => g.requests.map((r) => r.id)),
  );

  protected headingId(index: number): string {
    return `request-group-${this.uid}-${index}`;
  }

  /** Focus moves to the card that took the deleted one's place, else the previous one. */
  protected onDeleted(request: RequestNode): void {
    const index = this.order().indexOf(request.id);
    afterNextRender(
      () => {
        const cards = this.cards();
        const next = cards[index] ?? cards[index - 1];
        if (next) {
          next.focus();
        } else {
          this.lastRemoved.emit();
        }
      },
      { injector: this.injector },
    );
  }
}
