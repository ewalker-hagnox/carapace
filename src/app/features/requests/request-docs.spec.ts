import { TestBed } from '@angular/core/testing';
import { RequestDocs } from './request-docs';

describe('RequestDocs', () => {
  let service: RequestDocs;

  beforeEach(() => {
    TestBed.configureTestingModule({});
    service = TestBed.inject(RequestDocs);
  });

  it('should be created', () => {
    expect(service).toBeTruthy();
  });
});
