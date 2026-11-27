import React, { useState as useS } from 'react';
import * as api from './api';
import { Store } from "../store";
const fs = require('fs');
export * from './types';

/** Options for the widget. */
export interface Options extends Base { size: number; render(): void }
export type Id = string | number;
export enum Color { Red = 1, Green }

export abstract class Widget<T> extends Component<T> implements Options, Other {
  private count = 0;
  static create = (o: Options): Widget<any> => new Button(o);
  constructor(private store: Store) { super(); }
  render(): void { this.update(api.fetch(1)); helper(); }
  protected update(x: Id) { this.count++; }
}

export const helper = async (a: number) => { return useS(a); };
export function App() { return <Layout title="x"><Widget.Item /></Layout>; }
const LIMIT = 5;

describe('Widget', () => {
  it('renders', () => { expect(helper(1)).toBe(1); });
});
