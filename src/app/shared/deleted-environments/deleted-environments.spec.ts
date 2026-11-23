import { TestBed } from '@angular/core/testing';
import { environment } from '../../core/ipc/config.fixture';
import { DeletedEnvironments } from './deleted-environments';

describe('DeletedEnvironments', () => {
  let service: DeletedEnvironments;

  beforeEach(() => {
    TestBed.configureTestingModule({});
    service = TestBed.inject(DeletedEnvironments);
  });

  it('remembers the name and kind of a deleted environment, nothing else', () => {
    service.add('e1', environment('e1', 'Prod', 'production', [{ name: 'a' } as never]));
    expect(service.find('e1')).toEqual({ name: 'Prod', kind: 'production' });
    expect(service.find('e2')).toBeNull();
    expect(service.find(null)).toBeNull();
  });
});
