export interface Group {
  id: string;
  name: string;
  description: string;
  user_selectable: boolean;
  sort_order: number;
  /** Place in the list that automatic routing tries, or null when not in it. */
  auto_position: number | null;
  billing_ratio: string;
  /** User IDs explicitly authorized for this private group (admin views). */
  authorized_user_ids?: string[];
  created_at: string;
  updated_at: string;
}

export interface CreateGroupInput {
  name: string;
  description?: string;
  user_selectable?: boolean;
  add_to_auto?: boolean;
  sort_order?: number;
  billing_ratio?: string;
  authorized_user_ids?: string[];
}

export interface UpdateGroupInput {
  name?: string;
  description?: string;
  user_selectable?: boolean;
  sort_order?: number;
  billing_ratio?: string;
  authorized_user_ids?: string[];
}
