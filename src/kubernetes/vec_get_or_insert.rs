pub(crate) fn vec_get_or_insert<T, P>(vec: &mut Vec<T>, predicate: P) -> &mut T
where
    P: Fn(&T) -> bool,
    T: Default,
{
    if let Some(position) = vec.iter().position(predicate) {
        vec.get_mut(position).expect("item to be present")
    } else {
        vec.push(T::default());
        vec.last_mut().expect("last item to be present")
    }
}
