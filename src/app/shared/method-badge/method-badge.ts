import { Component, computed, input } from '@angular/core';
import { TuiBadge } from '@taiga-ui/kit';
import type { HttpMethod } from '../../core/ipc/config.models';
import { methodAppearance, methodShort } from '../../features/requests/http-method';

/** The HTTP method in a badge coloured by method; the word always carries the meaning. */
@Component({
  imports: [TuiBadge],
  selector: 'app-method-badge',
  styleUrl: './method-badge.scss',
  templateUrl: './method-badge.html',
})
export class MethodBadge {
  readonly method = input.required<HttpMethod>();
  /** The full word (the request bar) instead of the short label (tree, tabs, cards). */
  readonly full = input(false);
  readonly size = input<'s' | 'm'>('s');

  protected readonly appearance = computed(() => methodAppearance(this.method()));
  protected readonly text = computed(() =>
    this.full() ? this.method() : methodShort(this.method()),
  );
}
